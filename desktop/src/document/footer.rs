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
            && !edits.unwrap().pending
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
                && (draft.answer.choice.is_empty() || i.accepts(&draft.answer.choice))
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
                .gap_1()
                .id("review-conflict")
                .role(Role::Alert)
                .child(
                    small()
                        .text_color(rgb(GOLD))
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
                let n = a
                    .items
                    .iter()
                    .filter(|i| {
                        if kind == Kind::Todo {
                            i.saved.choice != "open"
                        } else {
                            i.answered()
                        }
                    })
                    .count();
                let count = a.items.len();
                let state = match kind {
                    Kind::Spec => "answered",
                    Kind::Todo => "finished",
                    _ => "decided",
                };
                let count_text = if count == 0 {
                    "No findings".into()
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
                    nav = nav.child(small().child(count_text));
                }
                if let Some(item) = r.item()
                    && !r.review.list
                    && item.answer_line.is_none()
                {
                    footer = footer.child(self.review_fields(id, cx));
                }
                let dirty = edits.is_some_and(|e| !e.drafts.is_empty());
                if count > 0 {
                    let mut actions = group();
                    if dirty {
                        let retry =
                            edits.is_some_and(|e| e.message == Some(crate::answers::SAVE_FAILED));
                        actions = actions.child(key(
                            "save-review",
                            if retry { "Save again" } else { "Save changes" },
                            Button::Primary,
                            Op::Save,
                            cx,
                        ));
                    }
                    let send = match kind {
                        Kind::Spec => "Send answers",
                        Kind::Audit => "Plan the accepted fixes",
                        _ => "Tell the agent",
                    };
                    let target = self.view.send_target().cloned();
                    let message = edits.and_then(|e| e.message).unwrap_or(if dirty {
                        "Not saved"
                    } else if target.as_ref().is_ok_and(|target| {
                        edits.is_some_and(|e| {
                            e.notified(&self.view.instance, &target.lifetime, &d.hash)
                        })
                    }) {
                        "Sent"
                    } else if let Err(reason) = target {
                        reason
                    } else {
                        "Not sent"
                    });
                    actions = actions.child(key(
                        "send-review",
                        send,
                        if dirty {
                            Button::Neutral
                        } else {
                            Button::Primary
                        },
                        Op::Send(target.ok()),
                        cx,
                    ));
                    footer = footer.child(
                        actions.child(
                            small()
                                .id("review-outcome")
                                .role(gpui::Role::Status)
                                .aria_label(message)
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
            if kind == Kind::Audit && count <= 8 {
                for n in 0..count {
                    page = page.child(self.document_control(
                        id,
                        Control::number(("finding", n), (n + 1).to_string(), n == index),
                        Op::At(n),
                        cx,
                    ));
                }
            } else {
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
