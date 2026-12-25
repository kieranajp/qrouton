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
    fn finding_numbers(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let r = &self.workspace.readers[id];
        let mut numbers = row().w_full().flex_wrap().gap(units(KEY_GAP));
        for (n, item) in r.source.artifact.items.iter().enumerate() {
            let selected = !r.review.list && n == r.review.index;
            let number = Control::number(("finding", n), (n + 1).to_string(), selected)
                .decided(item.answered() && !selected);
            numbers = numbers.child(self.document_control(id, number, Op::At(n), cx));
        }
        numbers
    }
    fn task_card(&self, id: &str, n: usize, open: bool, cx: &mut Context<Self>) -> Div {
        let r = &self.workspace.readers[id];
        let doc = &r.source.doc;
        let item = &r.source.artifact.items[n];
        let i = item.lines.start;
        let answer = self.local(doc, item);
        let state = match answer.choice.as_str() {
            "done" => ui::TaskState::Done,
            "skipped" => ui::TaskState::Skipped,
            _ => ui::TaskState::Open,
        };
        let detail = if open {
            String::new()
        } else if answer.note.is_empty() && answer.choice == "skipped" {
            "Not needed".into()
        } else {
            answer.note
        };
        let button = Control::review_row(
            ("review-line", i),
            item.title.clone(),
            detail,
            open,
            Some(state),
        );
        let mut card = column()
            .w_full()
            .child(self.document_control(id, button, Op::At(n), cx));
        if open {
            let mut body = column()
                .w_full()
                .gap(units(10.))
                .px(units(14.))
                .pb(units(14.));
            for field in &item.fields {
                let name = field.name.as_str();
                let at = field.lines.start;
                let span = r.source.lines[at].span.clone();
                if !overlapping(&r.matches, &span).is_empty()
                    || doc.line > 0 && (doc.line..=doc.to.max(doc.line)).contains(&(at as i32 + 1))
                {
                    continue;
                }
                let value = field.value.as_str();
                let code = value.strip_prefix('`').and_then(|s| s.strip_suffix('`'));
                let well = name == "Run" || code.is_some();
                let value = code.unwrap_or(value);
                let start = span.start + doc.text[span].rfind(value).unwrap_or_default();
                let block = Block::literal(value, start);
                let cell = self.page_row(
                    Page::Document(id.into(), doc.hash.clone()),
                    at,
                    &block,
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(well, |d| mono(CODE.apply(d)).text_color(rgb(ACCENT_TEXT))),
                    Marks {
                        selected: r.selection(),
                        ..Default::default()
                    },
                    cx,
                );
                let mut content = row()
                    .flex_1()
                    .min_w_0()
                    .when(well, |d| {
                        d.bg(rgb(WELL))
                            .min_h(units(38.))
                            .rounded(units(RADIUS))
                            .py(units(4.))
                            .px(units(8.))
                    })
                    .child(cell);
                if well {
                    let copied = matches!(&self.copied,Some((Copied::Task(doc,line),_)) if doc==id && *line==at);
                    let copy = Control::feedback(("copy-task", at), "Copy", "Copied", copied)
                        .size(ui::KeySize::Small);
                    content = content.child(self.document_control(
                        id,
                        copy,
                        Op::CopyTask(at, value.to_owned()),
                        cx,
                    ));
                }
                body = body.child(
                    row()
                        .child(small().w(units(48.)).child(field.name.clone()))
                        .child(self.workspace.measurement.task_line(&r.scroll, at))
                        .child(content),
                );
            }
            card = card
                .bg(rgb(RAISED))
                .rounded(units(RADIUS))
                .border_b(units(STRONG_DEPTH))
                .border_color(rgb(BLUE))
                .mb(units(7.))
                .child(body.child(self.review_fields(id, cx)));
        }
        card
    }
    fn item_row(&self, id: &str, n: usize, margin: f32, cx: &mut Context<Self>) -> Div {
        let a = &self.workspace.readers[id].source.artifact;
        let item = &a.items[n];
        let i = item.lines.start;
        let kind = a.kind.unwrap();
        let mut body = column().w_full().px(units((margin - 14.).max(2.)));
        if kind == Kind::Audit && n == 0 {
            body = body.child(
                column()
                    .px(units(14.))
                    .py(units(4.))
                    .child(self.finding_numbers(id, cx)),
            );
        }
        if kind == Kind::Audit && (n == 0 || a.items[n - 1].group != item.group) {
            let undecided = a
                .items
                .iter()
                .filter(|other| other.group == item.group && !other.answered())
                .count();
            body = body.child(
                row()
                    .px(units(14.))
                    .pt(units(18.))
                    .child(heading(DIALOG_TITLE).child(item.group.clone()))
                    .child(small().child(format!("{undecided} to decide"))),
            );
        }
        let caption = match item.saved.choice.as_str() {
            "accept" => "Accepted",
            "reject" => "Rejected",
            "defer" => "Deferred",
            _ if item.answered() => "Answered",
            _ => "",
        };
        let button = Control::review_row(
            ("review-line", i),
            format!("{}    {}", item.key, item.title),
            caption.into(),
            false,
            None,
        );
        body.child(self.document_control(id, button, Op::At(n), cx))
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
                       task: Option<ui::TaskState>,
                       op: Op,
                       cx: &mut Context<Self>| {
            let button = Control::review_row(("review-line", i), label, detail, active, task);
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
                                None,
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
                    let left = |range: Range<usize>| {
                        a.items
                            .iter()
                            .filter(|item| range.contains(&item.lines.start) && !item.answered())
                            .count()
                    };
                    if !mark && !hit {
                        let group = a.sections.iter().find(|s| s.lines.start == i);
                        if a.title_line == Some(i) || group.is_some() {
                            let n = left(group.map_or(0..usize::MAX, |s| s.lines.clone()));
                            let text = if n == 0 {
                                "Nothing left to do".into()
                            } else {
                                format!("{n} left")
                            };
                            let heading = if group.is_some() {
                                heading(DIALOG_TITLE)
                            } else {
                                title()
                            };
                            let line = self.page_row(
                                Page::Document(id.into(), doc.hash.clone()),
                                i,
                                &r.source.blocks[i],
                                heading,
                                Marks {
                                    selected: r.selection(),
                                    ..Default::default()
                                },
                                cx,
                            );
                            let block = if group.is_some() { row() } else { column() };
                            return Some(
                                block
                                    .w_full()
                                    .px(units(margin))
                                    .pt(units(14.))
                                    .gap(units(GAP))
                                    .child(line)
                                    .child(small().child(text))
                                    .into_any_element(),
                            );
                        }
                    }
                    if let Some((n, item)) = a
                        .items
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, item)| item.lines.contains(&i))
                    {
                        if hit || mark && i != item.lines.start {
                            return None;
                        }
                        let open = index == n && !r.review.collapsed;
                        if i != item.lines.start {
                            if !open || item.fields.iter().any(|f| f.lines.contains(&i)) {
                                return hidden();
                            }
                            return self.diagram_line(id, i, compact, cx);
                        }
                        let card = self.task_card(id, n, open, cx);
                        return Some(
                            marked(column())
                                .px(units((margin - 14.).max(2.)))
                                .child(card)
                                .into_any_element(),
                        );
                    }
                }
                Kind::Spec | Kind::Audit if !a.items.is_empty() => {
                    if r.review.list {
                        if let Some(n) = a.items.iter().position(|item| item.lines.start == i) {
                            return Some(self.item_row(id, n, margin, cx).into_any_element());
                        }
                        if kind == Kind::Audit && a.sections.iter().any(|s| s.lines.contains(&i))
                            || kind == Kind::Spec && i >= a.items[0].lines.start
                        {
                            return hidden();
                        }
                    } else {
                        let item = r.item()?;
                        if !item.lines.contains(&i) {
                            return hidden();
                        }
                        if hit
                            || mark
                                && i != item.lines.start
                                && item.answer_line != Some(i)
                                && !item.options.iter().any(|(line, _)| *line == i)
                        {
                            return None;
                        }
                        if i == item.lines.start {
                            let mut body = marked(column())
                                .px(units(margin))
                                .gap(units(10.))
                                .py(units(10.));
                            if kind == Kind::Audit {
                                body = body.child(self.finding_numbers(id, cx));
                            }
                            let n = a.items.iter().filter(|item| item.answered()).count();
                            let label = if kind == Kind::Spec {
                                format!("{n} of {} answered", a.items.len())
                            } else {
                                format!("{} · {} of {}", item.group, index + 1, a.items.len())
                            };
                            return Some(
                                body.child(
                                    row()
                                        .child(
                                            mono(small())
                                                .text_color(rgb(if kind == Kind::Spec {
                                                    QUIET
                                                } else {
                                                    BRIGHT
                                                }))
                                                .child(item.key.clone()),
                                        )
                                        .child(small().child(label)),
                                )
                                .child(title().child(item.title.clone()))
                                .into_any_element(),
                            );
                        }
                        if let Some(field) = item.fields.iter().find(|f| f.lines.start == i) {
                            let span = r.source.lines[i].span.clone();
                            let raw = &doc.text[span.clone()];
                            let value = raw.split_once(':').unwrap().1.trim_start();
                            let mut body = column()
                                .w_full()
                                .px(units(margin))
                                .py(units(5.))
                                .gap(units(5.));
                            match field.name.as_str() {
                                "Locations" => {
                                    let mut keys = row().flex_wrap();
                                    for (n, path) in value
                                        .split(',')
                                        .map(|s| s.trim().trim_matches('`'))
                                        .filter(|s| !s.is_empty())
                                        .enumerate()
                                    {
                                        let copy =
                                            Control::location(("location", n), path.to_owned());
                                        keys = keys.child(self.document_control(
                                            id,
                                            copy,
                                            Op::CopyTask(i, path.into()),
                                            cx,
                                        ));
                                    }
                                    return Some(body.child(keys).into_any_element());
                                }
                                "Proposed fix" => {
                                    body = body.child(heading(DIALOG_TITLE).child("Suggested fix"))
                                }
                                "Evidence" | "Verdict" => (),
                                _ => body = body.child(small().child(field.name.clone())),
                            }
                            let block = Block::literal(value, span.end - value.len());
                            let line = self.page_row(
                                Page::Document(id.into(), doc.hash.clone()),
                                i,
                                &block,
                                PROSE.apply(div()),
                                Marks {
                                    selected: r.selection(),
                                    ..Default::default()
                                },
                                cx,
                            );
                            return Some(body.child(line).into_any_element());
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
        note = note.child(small().child(label));
        note = if matches!(&self.editor,Editor::Note{document,..} if document==id) {
            note.child(row().child(self.search_box(label, None, cx)))
        } else {
            note.child(row().child(self.note_preview(id, label, answer.note, cx)))
        };
        if !options.is_empty() {
            let mut buttons = row().flex_wrap().justify_end().gap(units(KEY_GAP));
            for &(choice, caption) in options {
                buttons = buttons.child(
                    self.document_control(
                        id,
                        Control::button(
                            choice,
                            caption,
                            if choice == "done" {
                                Button::Primary
                            } else {
                                Button::Neutral
                            },
                        )
                        .selected(choice == answer.choice),
                        Op::Pick(choice.into()),
                        cx,
                    ),
                );
            }
            note = note.child(buttons);
        }
        note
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
    assert_eq!(
        r.item().unwrap().field("Run").unwrap().value,
        "`make check`"
    );
    assert!(r.item().unwrap().field("Check").is_none());
}
