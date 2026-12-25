use super::*;
use crate::artifacts::Kind;
impl Workbench {
    pub(super) fn review_footer(
        &self,
        id: &str,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.view.selected_tab() != Some(id) {
            return None;
        }
        let r = self.workspace.readers.get(id)?;
        let a = &r.source.artifact;
        let d = &r.source.doc;
        let edits = self.edits(d);
        let kind = a.kind;
        if !r.review.plain && r.structured().is_none() && edits.is_none() {
            return None;
        }
        let mut footer = column()
            .flex_none()
            .px(units(if compact { 10. } else { READING_MARGIN }))
            .py(units(10.))
            .gap(units(8.))
            .bg(rgb(SHELL));
        let group = || row().flex_wrap().gap(units(KEY_GAP)).min_w_0();
        let key = |name: &'static str,
                   label: &'static str,
                   button: Button,
                   op: Op,
                   cx: &mut Context<Self>| {
            let button = Control::button(name, label, button).size(if compact {
                ui::KeySize::Small
            } else {
                ui::KeySize::Standard
            });
            let button = if op == Op::Follow {
                button.selected(r.review.follow)
            } else {
                button
            };
            self.document_control(id, button, op, cx)
        };
        if let Some((k, draft)) = edits.and_then(|e| e.conflicts(&self.view.instance, d, a))
            && !edits.unwrap().pending()
        {
            let item = a.item(k);
            let mut buttons = group()
                .child(key(
                    "copy-draft",
                    "Copy it",
                    Button::Neutral,
                    Op::CopyDraft(k.clone()),
                    cx,
                ))
                .child(key(
                    "discard-draft",
                    "Discard it",
                    Button::Neutral,
                    Op::Discard(k.clone()),
                    cx,
                ));
            if let Some(i) = item
                && draft.compatible(i)
            {
                buttons = buttons.child(key(
                    "reapply",
                    "Reapply",
                    Button::Neutral,
                    Op::Reapply(k.clone()),
                    cx,
                ));
            }
            let reason = if item.is_some() {
                "The document changed."
            } else {
                "This item was removed."
            };
            let mut notice = column()
                .p_2()
                .bg(rgb(POINTED))
                .border_b(units(STRONG_DEPTH))
                .border_color(rgb(GOLD))
                .rounded(units(RADIUS))
                .gap_1()
                .id("review-conflict")
                .role(Role::Alert)
                .child(
                    small()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(BRIGHT))
                        .truncate()
                        .child(format!("{reason} Your draft for {}", draft.title)),
                )
                .child(div().truncate().child(draft.copy().replace('\n', " · ")));
            if let Some(i) = item {
                notice = notice.child(
                    small()
                        .child(format!(
                            "Now · {}   {} {}",
                            i.title, i.saved.choice, i.saved.note
                        ))
                        .truncate(),
                );
            }
            return Some(footer.child(notice.child(buttons)));
        }
        let kind = kind?;
        let index = r.review.index;
        let structured = r.structured().is_some();
        let mut nav = group();
        if structured {
            if kind == Kind::Research {
                nav = nav.child(key(
                    "expand-sections",
                    if r.review.all {
                        "Collapse all"
                    } else {
                        "Expand all"
                    },
                    Button::Neutral,
                    Op::All,
                    cx,
                ));
            }
            if kind == Kind::Plan {
                let s = &a.sections[index];
                nav = nav.child(key("follow", "Follow", Button::Neutral, Op::Follow, cx));
                if s.phase.is_some() {
                    nav = nav.child(small().child(format!("{} of {} verified", s.met, s.total)));
                }
            }
            if matches!(kind, Kind::Spec | Kind::Todo | Kind::Audit) {
                let n = a.items.iter().filter(|i| i.answered()).count();
                let count = a.items.len();
                let state = match kind {
                    Kind::Spec => "answered",
                    Kind::Todo => "finished",
                    _ => "decided",
                };
                let count_text = if count == 0 {
                    if kind == Kind::Todo {
                        "No to-dos".into()
                    } else {
                        "No findings".into()
                    }
                } else if kind == Kind::Todo && n == count {
                    "Nothing left".into()
                } else {
                    format!("{n} of {count} {state}")
                };
                if count > 0 && kind != Kind::Todo {
                    nav = nav.child(key(
                        "review-index",
                        match (kind, r.review.list) {
                            (Kind::Audit, false) => "All findings",
                            (Kind::Audit, true) => "Finding",
                            (Kind::Spec, false) => "Questions",
                            _ => "Question",
                        },
                        Button::Neutral,
                        Op::List,
                        cx,
                    ));
                }
                if kind == Kind::Todo || r.review.list || count == 0 {
                    nav = nav.child(
                        small()
                            .id("review-progress")
                            .role(gpui::Role::Status)
                            .aria_label(count_text.clone())
                            .child(count_text),
                    );
                }
                if kind != Kind::Todo
                    && let Some(item) = r.item()
                    && !r.review.list
                    && item.answer_line.is_none()
                {
                    footer = footer.child(self.review_fields(id, cx));
                }
                if count > 0 {
                    let mut actions = group();
                    if edits.is_some_and(crate::answers::Answers::retryable) {
                        actions = actions.child(key(
                            "save-review",
                            "Save again",
                            Button::Strong,
                            Op::Save,
                            cx,
                        ));
                    }
                    let send = match kind {
                        Kind::Spec => "Send answers",
                        Kind::Audit => "Plan the accepted fixes",
                        _ => "Tell the agent",
                    };
                    let target = self.send_status(r);
                    let message = match target {
                        Err(reason) => reason.into(),
                        Ok(_) if edits.and_then(|e| e.message).is_some() => {
                            edits.unwrap().message.unwrap().into()
                        }
                        Ok(_) if kind == Kind::Audit => {
                            let accepted = a
                                .items
                                .iter()
                                .filter(|i| i.saved.choice == "accept")
                                .count();
                            if count > n {
                                format!("{accepted} accepted, {} to decide", count - n)
                            } else {
                                format!("{accepted} accepted")
                            }
                        }
                        Ok(_) => String::from("Not sent"),
                    };
                    actions = actions.child(key(
                        "send-review",
                        send,
                        Button::Primary,
                        Op::Send(target.ok().cloned()),
                        cx,
                    ));
                    footer = footer.child(
                        actions.child(
                            small()
                                .id("review-outcome")
                                .role(gpui::Role::Status)
                                .aria_label(message.clone())
                                .child(message),
                        ),
                    );
                }
            }
        }
        let mut page = nav
            .child(ui::segmented(
                kind.label(),
                "Document",
                !structured,
                |control, plain| self.document_control(id, control, Op::Plain(plain), cx),
            ))
            .child(div().flex_1());
        let count = if kind == Kind::Plan {
            a.sections.len()
        } else {
            a.items.len()
        };
        if structured && count > 1 && !r.review.list && kind != Kind::Todo {
            if kind == Kind::Spec && count <= 8 {
                let mut loaves = row()
                    .gap(units(4.))
                    .id("review-position")
                    .role(Role::Group)
                    .aria_label(format!("Question {} of {count}", index + 1));
                for (n, item) in a.items.iter().enumerate() {
                    loaves = loaves.child(div().w(units(12.)).h(units(7.)).rounded(units(2.)).bg(
                        rgb(if n == index {
                            BLUE
                        } else if item.answered() {
                            DIM
                        } else {
                            EDGE
                        }),
                    ));
                }
                page = page.child(loaves);
            } else if kind != Kind::Audit {
                page = page.child(small().child(format!("{} of {count}", index + 1)));
            }
            for (prev, icon, name) in [
                (true, ActionIcon::Left, "Previous"),
                (false, ActionIcon::Right, "Next"),
            ] {
                let pos = if prev {
                    (index + count - 1) % count
                } else {
                    (index + 1) % count
                };
                page = page.child(self.document_control(
                    id,
                    Control::icon(name, name, icon, None),
                    Op::At(pos),
                    cx,
                ));
            }
        }
        Some(footer.child(page))
    }
}
