use super::*;
use crate::artifacts::Kind;
#[derive(Default)]
pub(super) struct Pager {
    scroll: gpui::ScrollHandle,
    layout: Cell<Option<(usize, usize, f32, f32, bool)>>,
}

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
            .pl(units(if compact { 10. } else { READING_MARGIN }))
            .pr(units(if compact { 10. } else { 20. }))
            .py(units(10.))
            .gap(units(14.))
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
            self.document_control(id, button, op, cx)
        };
        if let Some((k, draft)) = edits.and_then(|e| e.conflicts(&self.view.instance, d, a))
            && !edits.unwrap().pending()
            && !(r.review.list
                && r.structured() == Some(Kind::Spec)
                && a.item(k).is_none_or(|i| i.title != draft.title))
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
        let mut tally = None;
        if structured {
            if kind == Kind::Research {
                for (open, name, label) in [
                    (true, "expand-sections", "Expand all"),
                    (false, "collapse-sections", "Collapse all"),
                ] {
                    nav = nav.child(key(name, label, Button::Neutral, Op::All(open), cx));
                }
            }
            if kind == Kind::Plan && a.sections.iter().any(|s| s.phase.is_some()) {
                let mut progress = group();
                if let Some(n) = r.progress() {
                    let (label, _, _, _) = r.chapter(a.screens[n]);
                    progress = progress
                        .child(div().size(units(8.)).border_1().border_color(rgb(QUIET)))
                        .child(
                            small()
                                .text_color(rgb(TEXT))
                                .child(format!("First unmet · Phase {label}")),
                        )
                        .child(div().flex_1())
                        .child(
                            self.document_control(
                                id,
                                Control::button(
                                    "go-phase",
                                    format!("Go to phase {label}"),
                                    Button::Neutral,
                                )
                                .size(ui::KeySize::Small),
                                Op::At(n),
                                cx,
                            ),
                        )
                        .child(self.document_control(
                            id,
                            Control::follow(r.review.follow),
                            Op::Follow,
                            cx,
                        ));
                } else {
                    progress =
                        progress.child(small().text_color(rgb(GREEN)).child("All phases met"));
                }
                footer = footer.child(progress);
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
                let detail = kind == Kind::Audit && !r.review.list && count > 0;
                if detail {
                    nav = nav.child(key(
                        "review-index",
                        "All findings",
                        Button::Neutral,
                        Op::List,
                        cx,
                    ));
                }
                if kind != Kind::Spec {
                    tally = Some(
                        small()
                            .id("review-progress")
                            .role(gpui::Role::Status)
                            .aria_label(count_text.clone())
                            .child(count_text),
                    );
                }
                if detail
                    || kind == Kind::Spec
                        && !r.review.list
                        && r.item().is_some_and(|item| {
                            item.answer_line.is_none_or(|i| {
                                !overlapping(&r.matches, &r.source.lines[i].span).is_empty()
                            })
                        })
                {
                    footer = footer.child(self.review_fields(id, cx));
                }
                if count > 0 {
                    let mut actions = group();
                    if edits.is_some_and(|e| {
                        e.retryable() && e.conflicts(&self.view.instance, d, a).is_none()
                    }) && !(kind == Kind::Spec
                        && !r.review.list
                        && r.item()
                            .is_some_and(|q| edits.unwrap().drafts.contains_key(&q.key)))
                    {
                        actions = actions.child(key(
                            "save-review",
                            if kind == Kind::Spec {
                                strings::TRY_AGAIN
                            } else {
                                "Save again"
                            },
                            Button::Strong,
                            Op::Save,
                            cx,
                        ));
                    }
                    if detail {
                        if edits.is_some_and(|e| e.retryable()) {
                            footer = footer.child(actions);
                        }
                    } else {
                        let accepted = if kind == Kind::Audit {
                            let keys = a
                                .items
                                .iter()
                                .filter(|i| i.saved.choice == "accept")
                                .map(|i| i.key.as_str())
                                .collect::<Vec<_>>();
                            if !keys.is_empty() {
                                let preview = format!("Accepted: {}", keys.join(", "));
                                footer = footer.child(
                                    small()
                                        .id("accepted-findings")
                                        .role(Role::Status)
                                        .aria_label(preview.clone())
                                        .max_h(units(44.))
                                        .overflow_y_scroll()
                                        .child(preview),
                                );
                            }
                            keys.len()
                        } else {
                            0
                        };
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
                                if count > n {
                                    format!("{accepted} accepted, {} to decide", count - n)
                                } else {
                                    format!("{accepted} accepted")
                                }
                            }
                            Ok(_) if kind == Kind::Spec && count > n => format!(
                                "{} question{} still open. You can send what you have.",
                                count - n,
                                if count - n == 1 { "" } else { "s" }
                            ),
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
        }
        let switch = ui::segmented(kind.label(), "Document", !structured, |control, plain| {
            self.document_control(id, control, Op::Plain(plain), cx)
        });
        if structured && !a.screens.is_empty() {
            let count = a.screens.len() + 1;
            let position = if r.review.list { 0 } else { index + 1 };
            let mut controls = group();
            if kind == Kind::Spec
                && (r.review.list || r.item().is_none())
                && let Some((question, title)) = &r.review.returning
                && let Some(n) = a
                    .items
                    .iter()
                    .position(|q| q.key == *question && q.title == *title)
            {
                footer = footer.child(key(
                    "back-question",
                    "Back to question",
                    Button::Neutral,
                    Op::At(n),
                    cx,
                ));
            }
            let layout = (
                position,
                count,
                self.work_width(),
                self.view.scale(),
                compact,
            );
            if r.pager.layout.replace(Some(layout)) != Some(layout) {
                r.pager.scroll.scroll_to_item(position);
            }
            let dense = compact || count > 12;
            let own_row = compact || count > 16 || count >= 12 && self.work_width() < 600.;
            let mut markers = row()
                .gap_0()
                .id("review-position")
                .flex_none()
                .flex_wrap()
                .max_h(units(2. * MARKER_HEIGHT))
                .overflow_y_scroll()
                .track_scroll(&r.pager.scroll)
                .when(own_row, |d| d.w_full())
                .role(Role::Group)
                .aria_label(format!("{} of {count}", position + 1));

            for n in 0..count {
                let (name, color, op, gap) = if n == 0 {
                    ("Overview".to_owned(), None, Op::List, false)
                } else {
                    let p = a.screens[n - 1];
                    let (key, title, state, color) = r.chapter(p);
                    let gap = n == 1
                        || match p {
                            Screen::Section(i) => {
                                a.sections[i].phase.is_none()
                                    && !matches!(a.screens[n-2],Screen::Section(j) if a.sections[j].phase.is_none())
                            }
                            Screen::Decision(0) => true,
                            _ => false,
                        };
                    (
                        format!("{key} {title} {state}").trim().to_owned(),
                        color,
                        Op::At(n - 1),
                        gap,
                    )
                };
                let name = format!("{} of {count} · {name}", n + 1);
                markers = markers.child(
                    div()
                        .flex_none()
                        .when(gap, |d| d.pl(units(if dense { 6. } else { 9. })))
                        .child(
                            self.document_control(
                                id,
                                Control::marker(
                                    if n == 0 {
                                        "review-index".into()
                                    } else {
                                        format!("marker-{n}")
                                    },
                                    name,
                                    n == position,
                                    color,
                                    dense,
                                ),
                                op,
                                cx,
                            )
                            .reveal(&r.pager.scroll),
                        ),
                );
            }
            if own_row {
                footer = footer.child(markers);
            } else {
                controls = controls.child(markers);
            }
            controls = controls.child(switch).child(div().flex_1());
            let mut arrows = row().flex_none().child(
                small()
                    .mr(units(6.))
                    .child(format!("{} of {count}", position + 1)),
            );
            for (prev, icon, name) in [
                (true, ActionIcon::Left, "Previous"),
                (false, ActionIcon::Right, "Next"),
            ] {
                let target = if prev {
                    position.checked_sub(1)
                } else {
                    (position + 1 < count).then_some(position + 1)
                };
                let button = Control::icon(name, name, icon, None);
                arrows = arrows.child(if let Some(p) = target {
                    self.document_control(
                        id,
                        button,
                        if p == 0 { Op::List } else { Op::At(p - 1) },
                        cx,
                    )
                } else {
                    button.disabled()
                });
            }
            return Some(footer.child(controls.child(arrows)));
        }
        let mut page = if kind == Kind::Research {
            nav.child(div().flex_1()).child(switch)
        } else {
            nav.child(switch).child(div().flex_1())
        };
        page = page.children(tally);
        let count = a.items.len();
        if structured && count > 1 && !r.review.list && kind == Kind::Audit {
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
