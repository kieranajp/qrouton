use super::*;
use crate::{artifacts::Kind, field::Editor};
impl Workbench {
    pub(super) fn document_control(
        &self,
        id: &str,
        control: Control,
        op: Op,
        cx: &mut Context<Self>,
    ) -> ui::Action {
        self.bind(
            control,
            Intent::Review(id.into(), self.view.documents[id].hash.clone(), op),
            cx,
        )
    }
    pub(super) fn review_line(
        &self,
        id: &str,
        i: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let r = self.workspace.readers.get(id)?;
        let a = &r.source.artifact;
        let doc = &r.source.doc;
        let margin = if compact { 12. } else { READING_MARGIN };
        let hidden = || Some(div().h(units(0.)).into_any_element());
        let mark = doc.line > 0 && (doc.line..=doc.to.max(doc.line)).contains(&(i as i32 + 1));
        let hit = !overlapping(&r.matches, &r.source.lines[i].span).is_empty();
        if !mark && !hit && a.metadata.contains(&i) {
            return hidden();
        }
        let marked = |el: Div| {
            el.w_full().when(mark, |d| {
                d.bg(rgb(POINTED)).child(
                    small()
                        .text_color(rgb(GOLD))
                        .child(format!("Agent pointed here · {}", i + 1)),
                )
            })
        };
        let selected = self.view.selected_tab() == Some(id);
        let control = |label: String,
                       detail: String,
                       active: bool,
                       completed: bool,
                       op: Op,
                       cx: &mut Context<Self>| {
            let button = Control::review_row(("review-line", i), label, detail, active, completed);
            Some(
                marked(column())
                    .px(units(margin - 8.))
                    .py(units(2.))
                    .child(self.document_control(id, button, op, cx))
                    .into_any_element(),
            )
        };
        if selected && let Some(kind) = r.structured() {
            let index = r.review.index;
            match kind {
                Kind::Plan | Kind::Research => {
                    let (n, s) = a
                        .sections
                        .iter()
                        .enumerate()
                        .find(|(_, s)| s.lines.contains(&i))?;
                    if kind == Kind::Plan {
                        if n != index {
                            return hidden();
                        }
                    } else if !(n == 0 && s.title.eq_ignore_ascii_case("Summary")) {
                        let open = r.review.all || n == index && !r.review.collapsed;
                        if s.lines.start == i {
                            if mark || hit {
                                return None;
                            }
                            let end = r.source.lines[s.lines.end - 1].span.end;
                            let hits =
                                overlapping(&r.matches, &(r.source.lines[i].span.start..end)).len();
                            let label = format!("{}  {}", if open { "⌄" } else { "›" }, s.title);
                            return control(
                                label,
                                if hits == 0 || open {
                                    String::new()
                                } else {
                                    format!("{hits} found")
                                },
                                open,
                                false,
                                Op::At(n),
                                cx,
                            );
                        }
                        if !open {
                            return hidden();
                        }
                    }
                }
                Kind::Todo => {
                    if let Some((n, item)) = a
                        .items
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, item)| item.lines.contains(&i))
                    {
                        if item.lines.start == i {
                            if hit {
                                return None;
                            }
                            let answer = self.local(doc, item);
                            let state = match answer.choice.as_str() {
                                "done" => "✓",
                                "skipped" => "−",
                                _ => "□",
                            };
                            let detail = if answer.note.is_empty() && answer.choice == "skipped" {
                                "Not needed".into()
                            } else {
                                answer.note
                            };
                            return control(
                                format!("{state}  {}", item.title),
                                detail,
                                index == n,
                                answer.choice == "done",
                                Op::At(n),
                                cx,
                            );
                        }
                        if n != index {
                            return hidden();
                        }
                        if !hit
                            && !mark
                            && let Some((field, value)) = r.task_field(i)
                        {
                            let code = value.strip_prefix('`').and_then(|s| s.strip_suffix('`'));
                            let mut detail = row()
                                .w_full()
                                .gap(units(GAP))
                                .px(units(margin))
                                .py(units(4.))
                                .child(small().w(units(56.)).child(field.to_owned()))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .when(code.is_some(), |d| {
                                            mono(d).text_color(rgb(ACCENT_TEXT))
                                        })
                                        .child(code.unwrap_or(value).to_owned()),
                                );
                            if let Some(code) = code {
                                let copied = matches!(&self.copied,Some((Copied::Task(doc,line),_)) if doc==id && *line==i);
                                let copy =
                                    Control::feedback(("copy-task", i), "Copy", "Copied", copied)
                                        .size(ui::KeySize::Small);
                                detail = detail.child(self.document_control(
                                    id,
                                    copy,
                                    Op::CopyTask(i, code.to_owned()),
                                    cx,
                                ));
                            }
                            return Some(detail.into_any_element());
                        }
                    }
                }
                Kind::Spec | Kind::Audit if !a.items.is_empty() => {
                    if r.review.list {
                        if let Some((n, item)) = a
                            .items
                            .iter()
                            .enumerate()
                            .find(|(_, item)| item.lines.start == i)
                        {
                            let answer = self.local(doc, item);
                            return control(
                                format!("{}    {}", item.key, item.title),
                                answer.choice,
                                index == n,
                                false,
                                Op::At(n),
                                cx,
                            );
                        }
                        if i >= a.items[0].lines.start {
                            return hidden();
                        }
                    } else {
                        let item = r.item()?;
                        if !item.lines.contains(&i) {
                            return hidden();
                        }
                        if hit
                            || mark
                                && item.answer_line != Some(i)
                                && !item.options.iter().any(|(line, _)| *line == i)
                        {
                            return None;
                        }
                        if i == item.lines.start {
                            let n = a.items.iter().filter(|item| item.answered()).count();
                            let state = if kind == Kind::Spec {
                                "answered"
                            } else {
                                "decided"
                            };
                            return Some(
                                column()
                                    .px(units(margin))
                                    .gap(units(GAP))
                                    .py(units(10.))
                                    .child(
                                        row()
                                            .gap(units(GAP))
                                            .child(
                                                mono(small())
                                                    .text_color(rgb(GOLD))
                                                    .child(item.key.clone()),
                                            )
                                            .child(small().child(format!(
                                                "{n} of {} {state}",
                                                a.items.len()
                                            ))),
                                    )
                                    .child(title().child(item.title.clone()))
                                    .into_any_element(),
                            );
                        }
                        if let Some((_, letter)) = item.options.iter().find(|(line, _)| *line == i)
                        {
                            let text = &doc.text[r.source.lines[i].span.clone()];
                            let label = text
                                .split_once(". ")
                                .map_or(text, |(_, s)| s)
                                .replace("**", "");
                            let (caption, reason) = label
                                .split_once("(recommended:")
                                .map_or((label.as_str(), ""), |(title, why)| {
                                    (title.trim(), why.trim().trim_end_matches(')'))
                                });
                            let chosen = self.local(doc, item).choice == *letter;
                            let option = Control::answer_option(
                                ("answer-option", i),
                                letter.clone(),
                                caption.to_owned(),
                                reason.to_owned(),
                                chosen,
                            );
                            return Some(
                                marked(column())
                                    .px(units(margin))
                                    .py(units(3.))
                                    .child(self.document_control(
                                        id,
                                        option,
                                        Op::Pick(letter.clone()),
                                        cx,
                                    ))
                                    .into_any_element(),
                            );
                        }
                        if item.answer_line == Some(i) {
                            return Some(
                                marked(column())
                                    .px(units(margin))
                                    .py(units(6.))
                                    .child(self.review_fields(id, cx))
                                    .into_any_element(),
                            );
                        }
                        if item.answer_line.is_some_and(|start| i >= start) {
                            return hidden();
                        }
                    }
                }
                _ => (),
            }
        }
        self.diagram_line(id, i, compact, cx)
    }

    pub(super) fn review_fields(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let r = &self.workspace.readers[id];
        let label = if r.source.artifact.kind == Some(Kind::Spec) {
            "Note, or an answer of your own"
        } else {
            "Note"
        };
        let mut note = column().gap(units(6.));
        let answer = r
            .item()
            .map(|item| self.local(&r.source.doc, item))
            .unwrap_or_default();
        let options: &[(&str, &str)] = match r.source.artifact.kind {
            Some(Kind::Audit) => &[
                ("accept", "Accept"),
                ("reject", "Reject"),
                ("defer", "Defer"),
            ],
            Some(Kind::Todo) if answer.choice != "open" => &[("open", "Reopen")],
            Some(Kind::Todo) => &[("skipped", "Not needed"), ("done", "Done")],
            _ => &[],
        };
        if !options.is_empty() {
            let mut buttons = row().flex_wrap().gap(units(KEY_GAP));
            for &(choice, caption) in options {
                let face = if choice == answer.choice {
                    Button::Selected
                } else {
                    Button::Neutral
                };
                buttons = buttons.child(self.document_control(
                    id,
                    Control::button(choice, caption, face),
                    Op::Pick(choice.into()),
                    cx,
                ));
            }
            note = note.child(buttons);
        }
        note = note.child(small().child(label));
        if matches!(&self.editor,Editor::Note{document,..} if document==id) {
            return note.child(row().child(self.search_box(label, None, cx)));
        }
        let text = answer.note;
        let field = Control::review_row(
            "review-note",
            if text.is_empty() {
                "Add a note".into()
            } else {
                text
            },
            "Edit".into(),
            false,
            false,
        );
        note = note.child(
            div()
                .bg(rgb(SHELL))
                .border_1()
                .border_color(rgb(EDGE))
                .rounded(units(RADIUS))
                .child(self.document_control(id, field, Op::Note, cx)),
        );
        note
    }
}

impl Reader {
    fn task_field(&self, i: usize) -> Option<(&str, &str)> {
        if self
            .source
            .artifact
            .code
            .iter()
            .any(|block| block.contains(&i))
        {
            return None;
        }
        let text = &self.source.doc.text[self.source.lines[i].span.clone()];
        let (field, value) = text
            .trim()
            .trim_start_matches(['-', '+', '*'])
            .trim()
            .split_once(": ")?;
        matches!(field, "Where" | "Run" | "Check").then_some((field, value.trim()))
    }
}

#[test]
fn finding_a_nested_task_selects_the_child_and_keeps_fenced_commands_inert() {
    let mut r=Reader::new(Arc::new(Document{
        format:"markdown".into(),kind:Some("TODO".into()),
        text:"- [ ] Parent\n  - [ ] Child\n    - Run: `make check`\n    ```sh\n    Check: `example`\n    ```\n".into(),
        ..Default::default()
    }));
    r.find("make check", 0);
    assert_eq!(r.item().unwrap().title, "Child");
    assert_eq!(r.task_field(2), Some(("Run", "`make check`")));
    assert_eq!(r.task_field(4), None);
}
