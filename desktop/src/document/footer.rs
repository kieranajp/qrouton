use super::*;
use crate::{artifacts::Kind, ui::KeySize};

/// A standard key with its crust, the tallest thing in the last row.
const NAVIGATION: f32 = CONTROL_HEIGHT + KEY_DEPTH;

pub(super) fn footer(
    compact: bool,
    rows: Vec<gpui::AnyElement>,
    last: impl IntoElement + Styled,
) -> Div {
    let (left, right, top, bottom, gap) = if compact {
        (10., 10., 10., 10., 14.)
    } else {
        let top = if rows.is_empty() { 12. } else { 14. };
        (READING_MARGIN, 20., top, 11., 15.)
    };
    column()
        .flex_none()
        .pl(units(left))
        .pr(units(right))
        .pt(units(top))
        .pb(units(bottom))
        .gap(units(gap))
        .bg(rgb(FOOTER))
        .children(rows)
        .child(last.min_h(units(NAVIGATION)))
}

#[derive(Default)]
pub(super) struct Pager {
    pub(super) scroll: gpui::ScrollHandle,
    pub(super) layout: Cell<Option<(usize, usize, f32, f32, bool)>>,
}

impl DocumentPane {
    pub(super) fn review_footer(&self, id: &str, compact: bool) -> Option<Div> {
        if !self.selected(id) {
            return None;
        }
        let r = self.workspace.readers.get(id)?;
        let a = &r.source.artifact;
        let d = &r.source.doc;
        let edits = self.scope().edits;
        let kind = a.kind;
        if !r.review.plain && r.structured().is_none() && edits.is_none() {
            return None;
        }
        let mut rows = Vec::new();
        // The larger sizes would wrap these rows in a narrow pane.
        let narrow = compact || self.inputs.width < 560.;
        let note = if narrow { small } else { secondary };
        let group = || row().flex_wrap().gap(units(KEY_GAP)).min_w_0();
        let standard = if narrow {
            KeySize::Small
        } else {
            KeySize::Standard
        };
        let large = if compact {
            KeySize::Small
        } else {
            KeySize::Large
        };
        let sized = |name: &'static str, label: &'static str, button, size, op| {
            self.document_control(id, Control::button(name, label, button).size(size), op)
        };
        let key = |name, label, button, op| sized(name, label, button, standard, op);
        let alone = |name, label, button, op| sized(name, label, button, large, op);
        rows.extend(self.conflict_notice(id, note, key));
        let Some(kind) = kind else {
            return (!rows.is_empty()).then(|| footer(compact, rows, div()));
        };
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
                    nav = nav.child(key(name, label, Button::Neutral, Op::All(open)));
                }
            }
            if kind == Kind::Plan && a.sections.iter().any(|s| s.phase.is_some()) {
                let mut progress = group();
                if let Some(n) = r.progress() {
                    let (label, _, _, _) = r.chapter(a.screens[n]);
                    progress = progress
                        .child(div().size(units(8.)).border_1().border_color(rgb(QUIET)))
                        .child(
                            note()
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
                                .size(standard),
                                Op::At(n),
                            ),
                        )
                        .child(self.document_control(
                            id,
                            Control::follow(r.review.follow),
                            Op::Follow,
                        ));
                } else {
                    progress =
                        progress.child(note().text_color(rgb(GREEN)).child("All phases met"));
                }
                rows.push(
                    progress
                        .when(!compact, |el| el.min_h(units(NAVIGATION)).mb(units(2.)))
                        .into_any_element(),
                );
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
                    ));
                }
                if kind != Kind::Spec {
                    tally = Some(
                        note()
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
                    rows.push(self.review_fields(id).into_any_element());
                }
                if count > 0 {
                    let mut actions = group();
                    let shown = r.on_screen().map(|item| item.key.as_str());
                    let failed =
                        edits.is_some_and(|e| e.failed_beside(&self.shown.instance, d, a, shown));
                    if failed {
                        actions = actions.child(alone(
                            "save-others",
                            if kind == Kind::Spec {
                                strings::TRY_AGAIN
                            } else {
                                strings::SAVE_AGAIN
                            },
                            Button::Strong,
                            Op::Save,
                        ));
                    }
                    if detail {
                        if failed {
                            rows.push(actions.into_any_element());
                        }
                    } else {
                        let accepted = if kind == Kind::Audit {
                            let keys = a
                                .items
                                .iter()
                                .filter(|i| i.saved.choice == "accept")
                                .map(|i| i.id.as_str())
                                .collect::<Vec<_>>();
                            if !keys.is_empty() {
                                let preview = format!("Accepted: {}", keys.join(", "));
                                rows.push(
                                    note()
                                        .id("accepted-findings")
                                        .role(Role::Status)
                                        .aria_label(preview.clone())
                                        .max_h(units(44.))
                                        .overflow_y_scroll()
                                        .child(preview)
                                        .into_any_element(),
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
                        let target = r.send_status(&self.scope());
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
                        actions = actions.child(alone(
                            "send-review",
                            send,
                            Button::Primary,
                            Op::Send(target.ok().cloned()),
                        ));
                        rows.push(
                            actions
                                .child(
                                    note()
                                        .id("review-outcome")
                                        .role(gpui::Role::Status)
                                        .aria_label(message.clone())
                                        .child(message),
                                )
                                .into_any_element(),
                        );
                    }
                }
            }
        }
        let switch = ui::segmented(kind.label(), "Document", !structured, |control, plain| {
            self.document_control(id, control, Op::Plain(plain))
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
                rows.push(
                    key(
                        "back-question",
                        "Back to question",
                        Button::Neutral,
                        Op::At(n),
                    )
                    .into_any_element(),
                );
            }
            let layout = (
                position,
                count,
                self.inputs.width,
                self.inputs.controls.scale,
                compact,
            );
            if r.pager.layout.replace(Some(layout)) != Some(layout) {
                r.pager.scroll.scroll_to_item(position);
            }
            let dense = compact || count > 12;
            let own_row = compact || count > 16 || count >= 12 && self.inputs.width < 600.;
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
                            )
                            .reveal(&r.pager.scroll),
                        ),
                );
            }
            if own_row {
                rows.push(markers.into_any_element());
            } else {
                controls = controls.child(markers);
            }
            controls = controls.child(switch).child(div().flex_1());
            let mut arrows = row().flex_none().child(
                note()
                    .mr(units(6.))
                    .child(format!("{} of {count}", position + 1)),
            );
            for (prev, icon, name) in [
                (true, ActionIcon::Left, strings::PREVIOUS),
                (false, ActionIcon::Right, strings::NEXT),
            ] {
                let target = if prev {
                    position.checked_sub(1)
                } else {
                    (position + 1 < count).then_some(position + 1)
                };
                let button = Control::icon(name, name, icon, None).size(standard);
                arrows = arrows.child(if let Some(p) = target {
                    self.document_control(id, button, if p == 0 { Op::List } else { Op::At(p - 1) })
                } else {
                    button.disabled()
                });
            }
            return Some(footer(compact, rows, controls.child(arrows)));
        }
        let page = if kind == Kind::Research {
            nav.child(div().flex_1()).child(switch)
        } else {
            nav.child(switch).child(div().flex_1())
        };
        let mut steps = row().gap(units(KEY_GAP)).flex_none().children(tally);
        let count = a.items.len();
        if structured && count > 1 && !r.review.list && kind == Kind::Audit {
            for (prev, icon, name) in [
                (true, ActionIcon::Left, strings::PREVIOUS),
                (false, ActionIcon::Right, strings::NEXT),
            ] {
                let pos = if prev {
                    (index + count - 1) % count
                } else {
                    (index + 1) % count
                };
                steps = steps.child(self.document_control(
                    id,
                    Control::icon(name, name, icon, None).size(standard),
                    Op::At(pos),
                ));
            }
        }
        Some(footer(compact, rows, page.child(steps)))
    }

    /// Keeps a draft in reach when its item changed or went. A note still being typed moves here.
    fn conflict_notice(
        &self,
        id: &str,
        note: fn() -> Div,
        key: impl Fn(&'static str, &'static str, Button, Op) -> ui::Action,
    ) -> Option<gpui::AnyElement> {
        let r = &self.workspace.readers[id];
        let (a, d) = (&r.source.artifact, &r.source.doc);
        let edits = self.scope().edits?;
        let typing = self.editing(id).and_then(|e| e.note.as_deref());
        let shown = r.on_screen().map(|item| item.key.as_str());
        let (k, draft) = edits.conflict(&self.shown.instance, d, a, [typing, shown])?;
        let item = a.item(k);
        let field = self.editing_note(id, k);
        let listed = r.review.list
            && r.structured() == Some(Kind::Spec)
            && item.is_none_or(|i| i.title != draft.title);
        if field.is_none() && (listed || edits.saving(k)) {
            return None;
        }
        let mut buttons = row()
            .flex_wrap()
            .gap(units(KEY_GAP))
            .child(key(
                "copy-draft",
                strings::COPY_DRAFT,
                Button::Neutral,
                Op::CopyDraft(k.clone()),
            ))
            .child(key(
                "discard-draft",
                strings::DISCARD_DRAFT,
                Button::Neutral,
                Op::Discard(k.clone()),
            ));
        if item.is_some_and(|i| draft.compatible(i)) {
            buttons = buttons.child(key(
                "reapply",
                strings::REAPPLY,
                Button::Neutral,
                Op::Reapply(k.clone()),
            ));
        }
        let reason = if item.is_none() && a.kind == Some(Kind::Todo) {
            strings::TASK_GONE
        } else if item.is_none() {
            strings::ITEM_REMOVED
        } else if draft.elsewhere(&self.shown.instance) {
            strings::DOCUMENT_CHANGED
        } else {
            strings::ITEM_CHANGED
        };
        let mut notice = ui::notice("review-conflict")
            .aria_label(reason)
            .aria_description(format!("{}. {}", draft.title, draft.safe()))
            .p(units(14.))
            .gap(units(4.))
            .child(
                note()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(BRIGHT))
                    .child(reason),
            )
            .child(note().child(draft.title.clone()));
        notice = if let Some(editing) = field {
            notice
                .gap_2()
                .children(draft.chosen().map(|choice| {
                    let choice = choice_name(choice);
                    note().child(format!("You chose {choice}"))
                }))
                .child(row().child(self.field(editing, "Note", None)))
        } else {
            // A long note scrolls here, so the keys below stay on screen.
            notice.child(
                note()
                    .id("draft-safe")
                    .text_color(rgb(BRIGHT))
                    .max_h(units(120.))
                    .overflow_y_scroll()
                    .child(draft.safe()),
            )
        };
        if let Some(i) = item {
            let choice = match i.saved.choice.as_str() {
                "open" => "Open",
                choice => choice_name(choice),
            };
            notice = notice.child(
                note()
                    .child(format!("Now · {}   {choice} {}", i.title, i.saved.note))
                    .truncate(),
            );
        }
        Some(notice.child(buttons.pt(units(6.))).into_any_element())
    }
}
