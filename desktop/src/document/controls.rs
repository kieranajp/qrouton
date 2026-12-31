use super::*;
use crate::{
    artifacts::{Item, Kind},
    field::Field,
    pane::FieldInput,
};
impl Reader {
    pub(super) fn pointed(&self, line: usize) -> bool {
        let doc = &self.source.doc;
        doc.line > 0 && (doc.line..=doc.to.max(doc.line)).contains(&(line as i32 + 1))
    }
}
impl DocumentPane {
    pub(super) fn document_control(&self, id: &str, control: Control, op: Op) -> ui::Action {
        let hash = self.workspace.readers[id].source.doc.hash.clone();
        self.bind(control, Intent::Review(id.into(), hash, op))
    }
    fn finding_numbers(&self, id: &str) -> Div {
        let r = &self.workspace.readers[id];
        let mut numbers = row().w_full().flex_wrap().gap(units(5.));
        let mut findings: Vec<_> = r.source.artifact.items.iter().enumerate().collect();
        findings.sort_by_key(|(_, item)| (item.id.len(), &item.id, item.lines.start));
        for (n, item) in findings {
            let selected = !r.review.list && n == r.review.index;
            let mut number = Control::finding_number(
                ("finding", n),
                item.id[1..].into(),
                selected,
                &item.saved.choice,
            );
            if selected && let Some(focus) = &r.review.focus {
                number = number.track(focus);
            }
            numbers = numbers.child(self.document_control(id, number, Op::At(n)));
        }
        numbers
    }
    fn task_card(&self, id: &str, n: usize, open: bool, cx: &mut Context<Self>) -> Div {
        let r = &self.workspace.readers[id];
        let doc = &r.source.doc;
        let item = &r.source.artifact.items[n];
        let i = item.lines.start;
        let answer = self.scope().showing(doc, item);
        let state = match answer.choice.as_str() {
            "done" => ui::TaskState::Done,
            "skipped" => ui::TaskState::Skipped,
            _ => ui::TaskState::Open,
        };
        let detail = if open {
            String::new()
        } else if answer.failure.is_some() {
            strings::NOT_SAVED.into()
        } else if answer.note.is_empty() && answer.choice == "skipped" {
            strings::NOT_NEEDED.into()
        } else {
            answer.note
        };
        let pull = item.pull.as_ref().map(|pull| Reference {
            state: self
                .shown
                .pulls
                .get(&(pull.repo.to_lowercase(), pull.number))
                .copied(),
            pull: pull.clone(),
            settled: answer.choice != "open",
        });
        let mut button = task_row(
            ("review-line", i),
            item.title.clone(),
            detail,
            pull.as_ref().filter(|_| !open),
            open,
            state,
        );
        if (open || r.review.collapsed && r.review.index == n && r.task_group_line().is_none())
            && let Some(focus) = &r.review.focus
        {
            button = button.track(focus);
        }
        // A held press ends if the box changes sides. Twins look alike, so theirs ends with any
        // change to the file.
        let version = if item.twin { doc.hash.as_str() } else { "" };
        let mut tick = Control::task_box("tick", item.title.clone(), state)
            .content(|el| el.debug_selector(move || format!("tick-{i}")));
        if let Some((key, focus)) = &r.review.ticked
            && *key == item.key
        {
            tick = tick.track(focus);
        }
        let finish = answer.choice == "open";
        let key = pull.filter(|_| open).and_then(|pull| {
            let key = Control::pull("task-pull", &pull);
            Some(self.bind(key, pull.page()?))
        });
        let mut card = column().w_full().child(
            row()
                .w_full()
                .gap_0()
                .pl(units(14. - (TASK_BOX - 16.) / 2.))
                .child(
                    div()
                        .id(asking(item, &format!("tick {finish} {version}")))
                        .flex_none()
                        .child(self.document_control(id, tick, Op::Tick(n, finish))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.document_control(id, button, Op::At(n))),
                )
                .children(key.map(|key| {
                    div()
                        .id(asking(item, "pull"))
                        .flex_none()
                        .pr(units(14.))
                        .child(key)
                })),
        );
        if open {
            let mut body = column()
                .w_full()
                .gap(units(10.))
                .pl(units(if self.inputs.width < 500. { 14. } else { 43. }))
                .pr(units(14.))
                .pb(units(14.));
            for field in &item.fields {
                let name = field.name.as_str();
                let at = field.lines.start;
                let span = r.source.lines[at].span.clone();
                if !overlapping(&r.matches, &span).is_empty() || r.pointed(at) {
                    continue;
                }
                let value = field.value.as_str();
                let code = value.strip_prefix('`').and_then(|s| s.strip_suffix('`'));
                let well = name == "Run" || code.is_some();
                let value = code.unwrap_or(value);
                let start = span.start + doc.text[span].rfind(value).unwrap_or_default();
                let block = Block::literal(value, start);
                let cell = self.page_row(
                    id,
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
                    let copied = matches!(&self.inputs.copied,Some(Copied::Task(doc,line)) if doc==id && *line==at);
                    let copy = Control::feedback(
                        ("copy-task", at),
                        strings::COPY,
                        strings::COPIED,
                        copied,
                    )
                    .size(ui::KeySize::Small);
                    content = content.child(self.document_control(
                        id,
                        copy,
                        Op::CopyTask(at, value.to_owned()),
                    ));
                }
                body = body.child(
                    row()
                        .child(secondary().w(units(48.)).child(field.name.clone()))
                        .child(self.workspace.measurement.line(id, &r.scroll, at))
                        .child(content),
                );
            }
            card = card
                .bg(rgb(RAISED))
                .rounded(units(RADIUS))
                .border_b(units(STRONG_DEPTH))
                .border_color(rgb(BLUE))
                .mb(units(7.))
                .child(body.child(self.review_fields(id)));
        }
        card
    }
    fn item_row(&self, id: &str, n: usize, margin: f32) -> Div {
        let r = &self.workspace.readers[id];
        let a = &r.source.artifact;
        let item = &a.items[n];
        let i = item.lines.start;
        let mut body = column().w_full().px(units((margin - 14.).max(2.)));
        if n == 0 && a.title_line.is_none() {
            body = body.child(
                column()
                    .px(units(14.))
                    .py(units(4.))
                    .child(self.finding_numbers(id)),
            );
        }
        if n == 0 || a.items[n - 1].group != item.group {
            let (left, target) = a.group_target(a.group_range(n));
            let caption = if left == 0 {
                strings::DECIDED.into()
            } else {
                format!("{left} to decide")
            };
            let jump =
                Control::group_jump(("group", n), format!("{} · {caption}", item.group), caption);
            body = body.child(
                row()
                    .flex_wrap()
                    .px(units(14.))
                    .pt(units(18.))
                    .child(tight(heading(SESSION)).child(item.group.clone()))
                    .child(self.document_control(id, jump, Op::Jump(target.unwrap()))),
            );
        }
        let failed = self.scope().showing(&r.source.doc, item).failure.is_some();
        let caption = match item.saved.choice.as_str() {
            _ if failed => strings::NOT_SAVED,
            choice => crate::answers::decision(choice),
        };
        let mut button = finding_row(
            ("review-line", i),
            item.id.clone(),
            item.title.clone(),
            r.shown_impact(item),
            caption,
        );
        if r.review.index == n
            && let Some(focus) = &r.review.focus
        {
            button = button.track(focus);
        }
        body.child(self.document_control(id, button, Op::At(n)))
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
        let mark = r.pointed(i);
        let hit = !overlapping(&r.matches, &r.source.lines[i].span).is_empty();
        if !mark && !hit && a.metadata.contains(&i) {
            return hidden();
        }
        let marked = |el: Div| {
            el.w_full().when(mark, |d| {
                d.bg(rgb(POINTED)).child(
                    secondary()
                        .text_color(rgb(GOLD))
                        .child(format!("Agent pointed here · {}", i + 1)),
                )
            })
        };
        let selected = self.selected(id);
        if selected && let Some(kind) = r.structured() {
            let index = r.review.index;
            if matches!(kind, Kind::Plan | Kind::Spec | Kind::Research) {
                if let Some(row) = self.screen_line(id, i, margin, mark || hit, cx) {
                    return Some(row);
                }
                if kind != Kind::Spec || r.review.list || r.item().is_none() {
                    return self.diagram_line(id, i, compact);
                }
            }
            match kind {
                Kind::Todo => {
                    if !hit {
                        let group = a.sections.iter().find(|s| s.lines.start == i);
                        if a.title_line == Some(i) || group.is_some() {
                            let range = group.map_or(0..a.items.len(), |s| {
                                let start =
                                    a.items.partition_point(|t| t.lines.start < s.lines.start);
                                let end = a.items.partition_point(|t| t.lines.start < s.lines.end);
                                start..end
                            });
                            let (n, target) = a.group_target(range);
                            let text = if n == 0 {
                                "Nothing left to do".into()
                            } else {
                                format!("{n} left")
                            };
                            let heading = if group.is_some() {
                                heading(SESSION)
                            } else {
                                title()
                            };
                            let line = self.page_row(
                                id,
                                i,
                                &r.source.blocks[i],
                                heading,
                                Marks {
                                    selected: r.selection(),
                                    tight: group.is_some(),
                                    ..Default::default()
                                },
                                cx,
                            );
                            let block = if group.is_some() {
                                row().flex_wrap()
                            } else {
                                column().items_start()
                            };
                            let count = if let Some(target) = target {
                                let name = group.map_or("To-dos", |g| &g.title);
                                let mut jump = Control::group_jump(
                                    ("task-group", i),
                                    format!("{name} · {text}"),
                                    text,
                                );
                                if r.review.collapsed
                                    && r.task_group_line() == Some(i)
                                    && let Some(focus) = &r.review.focus
                                {
                                    jump = jump.track(focus);
                                }
                                self.document_control(id, jump, Op::Jump(target))
                                    .into_any_element()
                            } else {
                                secondary().child(text).into_any_element()
                            };
                            return Some(
                                marked(block)
                                    .w_full()
                                    .px(units(margin))
                                    .pt(units(14.))
                                    .gap(units(GAP))
                                    .child(line)
                                    .child(count)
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
                            return self.diagram_line(id, i, compact);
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
                        if a.title_line == Some(i) && !hit && !mark {
                            let title = self.page_row(
                                id,
                                i,
                                &r.source.blocks[i],
                                title(),
                                Marks {
                                    selected: r.selection(),
                                    ..Default::default()
                                },
                                cx,
                            );
                            let total = a.items.len();
                            let done = a.items.iter().filter(|item| item.answered()).count();
                            let summary = if total == done {
                                format!("All {total} decided")
                            } else {
                                format!("{done} of {total} decided")
                            };
                            return Some(
                                column()
                                    .w_full()
                                    .px(units(margin))
                                    .gap(units(8.))
                                    .child(self.finding_numbers(id).mb(units(14.)))
                                    .child(title)
                                    .child(
                                        PROSE
                                            .apply(div())
                                            .text_color(rgb(if total == done {
                                                GREEN
                                            } else {
                                                QUIET
                                            }))
                                            .child(summary),
                                    )
                                    .into_any_element(),
                            );
                        }
                        if let Some(n) = a.items.iter().position(|item| item.lines.start == i) {
                            return Some(self.item_row(id, n, margin).into_any_element());
                        }
                        if kind == Kind::Audit && a.sections.iter().any(|s| s.lines.contains(&i)) {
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
                                .gap(units(7.))
                                .pt(units(8.));
                            if kind == Kind::Audit {
                                body = body.child(self.finding_numbers(id).mb(units(14.)));
                            }
                            if kind == Kind::Spec {
                                body = body.child(self.question_heading(id));
                            } else {
                                let group = a.group_range(index);
                                let mut place = format!(
                                    "{} · {} of {}",
                                    item.group,
                                    index - group.start + 1,
                                    group.len()
                                );
                                if let Some(impact) = r.shown_impact(item) {
                                    place = format!("{place} · {impact}");
                                }
                                body = body.child(
                                    row()
                                        .child(
                                            mono(secondary())
                                                .text_color(rgb(BRIGHT))
                                                .id("finding-id")
                                                .when(doc.by_section, |el| {
                                                    el.role(Role::Label).aria_label(item.id.clone())
                                                })
                                                .child(item.id.clone()),
                                        )
                                        .child(
                                            secondary()
                                                .id("finding-place")
                                                .when(doc.by_section, |el| {
                                                    el.role(Role::Status).aria_label(place.clone())
                                                })
                                                .child(place),
                                        ),
                                );
                            }
                            return Some(
                                body.child(heading(READER_TITLE).child(item.title.clone()))
                                    .into_any_element(),
                            );
                        }
                        if kind == Kind::Audit {
                            let reason = |f: &crate::artifacts::Field| {
                                matches!(
                                    f.name.as_str(),
                                    "Tell" | "Behaviour risk" | "Impact" | "Confidence" | "Source"
                                )
                            };
                            if item.answer_line == Some(i) {
                                if mark {
                                    return None;
                                }
                                if !item.fields.iter().any(reason) {
                                    return hidden();
                                }
                                let toggle = Control::button(
                                    "why-finding",
                                    "Why it was flagged",
                                    Button::Neutral,
                                )
                                .size(ui::KeySize::Small)
                                .selected(r.review.reasons);
                                return Some(
                                    marked(row())
                                        .px(units(margin))
                                        .py(units(12.))
                                        .child(self.document_control(id, toggle, Op::Reasons))
                                        .into_any_element(),
                                );
                            }
                            if !r.review.reasons
                                && item.answer_line.is_some_and(|at| {
                                    !r.pointed(at)
                                        && overlapping(&r.matches, &r.source.lines[at].span)
                                            .is_empty()
                                })
                                && item
                                    .fields
                                    .iter()
                                    .any(|f| reason(f) && f.lines.contains(&i))
                            {
                                return hidden();
                            }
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
                                        ));
                                    }
                                    return Some(body.child(keys).into_any_element());
                                }
                                "Proposed fix" => {
                                    body = body.child(secondary().child("Suggested fix"))
                                }
                                "Evidence" | "Verdict" => (),
                                _ => body = body.child(secondary().child(field.name.clone())),
                            }
                            let block = r.source.blocks[i].prose_from(span.end - value.len());
                            let line = self.page_row(
                                id,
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
                            let chosen = self.scope().showing(doc, item).choice == *letter;
                            let option = answer_option(
                                "answer-option",
                                letter.clone(),
                                caption.to_owned(),
                                reason.to_owned(),
                                chosen,
                            );
                            return Some(
                                marked(column())
                                    .id(asking(item, item.option(letter).unwrap_or_default()))
                                    .px(units((margin - 14.).max(0.)))
                                    .py(units(4.))
                                    .when(
                                        item.options.first().is_some_and(|(line, _)| *line == i),
                                        |d| d.mt(units(12.)),
                                    )
                                    .child(self.document_control(
                                        id,
                                        option,
                                        Op::Pick(letter.clone()),
                                    ))
                                    .into_any_element(),
                            );
                        }
                        if item.answer_line == Some(i) {
                            return Some(
                                marked(column())
                                    .px(units(margin))
                                    .pt(units(20.))
                                    .child(self.review_fields(id))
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
        self.diagram_line(id, i, compact)
    }

    fn note_preview(&self, id: &str, label: &'static str, text: String) -> ui::Action {
        let mut preview = Field::note(text.clone());
        preview.move_to(0, false);
        let preview = preview.drawn();
        let hash = self.workspace.readers[id].source.doc.hash.clone();
        let intent = Intent::Review(id.to_owned(), hash.clone(), Op::Note);
        let controls = &self.inputs.controls;
        let ready = controls.top && self.workspace.enabled(&self.scope(), &intent);
        let editor = div()
            .size_full()
            .child(preview.clone().canvas("Add a note", None))
            .when(ready, |el| {
                let stamp = controls.stamp.clone();
                let sink = controls.sink.clone();
                let (id, text) = (id.to_owned(), text.clone());
                el.on_mouse_down(MouseButton::Left, move |e, window, cx| {
                    window.prevent_default();
                    let note = Event::Note {
                        stamp: stamp.clone(),
                        id: id.clone(),
                        hash: hash.clone(),
                        text: text.clone(),
                        press: e.clone(),
                        position: preview.position(e.position),
                    };
                    sink(note, window, cx);
                })
            });
        self.bind(Control::note(label, text, editor), intent)
    }

    /// Draws the open editor. The window owns its text and applies what happens to it here.
    pub(super) fn field(
        &self,
        editing: &Editing,
        label: &'static str,
        matches: Option<(usize, usize)>,
    ) -> gpui::Stateful<Div> {
        let controls = &self.inputs.controls;
        let editor = controls.editor;
        let writable = controls.top && !controls.switching;
        let input = (!editing.blocked).then(|| self.register.clone());
        let (press, drag, menu) = (
            controls.sink.clone(),
            controls.sink.clone(),
            controls.sink.clone(),
        );
        let stamp = controls.stamp.clone();
        editing
            .field
            .clone()
            .frame(true, label, matches, input)
            .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                window.prevent_default();
                if writable {
                    cx.stop_propagation();
                }
                let press_at = FieldInput::Press(e.clone());
                press(Event::Field(editor, press_at), window, cx);
            })
            .on_mouse_move(move |e, window, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    let at = FieldInput::Drag(e.position);
                    drag(Event::Field(editor, at), window, cx);
                }
            })
            .on_mouse_down(MouseButton::Right, move |e, window, cx| {
                window.prevent_default();
                let event = Event::Menu {
                    stamp: stamp.clone(),
                    at: e.position,
                    on: MenuTarget::Field,
                };
                menu(event, window, cx);
            })
    }

    pub(super) fn review_fields(&self, id: &str) -> Div {
        let r = &self.workspace.readers[id];
        let label = if r.source.artifact.kind == Some(Kind::Spec) {
            "Note, or an answer of your own"
        } else {
            "Note"
        };
        let mut note = column().gap(units(6.));
        let Some(item) = r.item() else {
            return note;
        };
        let answer = self.scope().showing(&r.source.doc, item);
        let kind = r.source.artifact.kind;
        let options: &[(&str, &str)] = match kind {
            Some(Kind::Audit) => &TRIAGE,
            Some(Kind::Todo) if answer.choice != "open" => &REOPEN,
            Some(Kind::Todo) => &FINISH,
            _ => &[],
        };
        if options.is_empty() {
            note = note.child(secondary().child(label));
        }
        let scope = self.scope();
        // A note in conflict is open in its notice instead.
        let conflicted = scope.edits.is_some_and(|edits| {
            let source = &r.source;
            edits.conflicted(scope.instance, &source.doc, &source.artifact, &item.key)
        });
        note = if let Some(editing) = self.editing_note(id, &item.key).filter(|_| !conflicted) {
            note.child(row().child(self.field(editing, label, None)))
        } else {
            note.child(row().child(self.note_preview(id, label, answer.note)))
        };
        let failure = answer.failure.map(|reason| {
            let unsaved = answer.unsaved.as_deref().map(|choice| match choice {
                "" => "You cleared the decision".to_owned(),
                choice => format!("You chose {}", choice_name(kind, choice)),
            });
            row()
                .w_full()
                .flex_wrap()
                .child(
                    secondary()
                        .id("review-failure")
                        .role(Role::Status)
                        .aria_label(reason)
                        .when_some(unsaved.clone(), |el, choice| el.aria_description(choice))
                        .text_color(rgb(RED))
                        .child(reason),
                )
                .children(unsaved.map(|choice| secondary().child(choice)))
                .child(div().flex_1())
        });
        if options.is_empty() {
            return note.children(failure);
        }
        let mut buttons = row()
            .id(asking(item, ""))
            .flex_wrap()
            .justify_end()
            .gap(units(KEY_GAP));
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
                ),
            );
        }
        let fields = row().w_full().flex_wrap();
        let input = note.flex_1().min_w(units(132.));
        let fields = if r.source.artifact.kind == Some(Kind::Audit) {
            fields.child(buttons).child(input)
        } else {
            fields.child(input).child(buttons)
        };
        let Some(failure) = failure else {
            return fields;
        };
        let again = Control::button("save-review", strings::SAVE_AGAIN, Button::Neutral)
            .size(ui::KeySize::Small);
        column()
            .w_full()
            .gap(units(10.))
            .child(fields)
            .child(failure.child(self.document_control(id, again, Op::Save)))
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

const TRIAGE: [(&str, &str); 3] = [
    ("accept", "Accept"),
    ("reject", "Reject"),
    ("defer", "Defer"),
];
const REOPEN: [(&str, &str); 1] = [("open", "Reopen")];
const FINISH: [(&str, &str); 2] = [("skipped", strings::NOT_NEEDED), ("done", "Done")];

/// What the key for a choice says. A question's options go by their letter.
pub(super) fn choice_name(kind: Option<Kind>, choice: &str) -> &str {
    if kind == Some(Kind::Spec) {
        return choice;
    }
    let mut keys = TRIAGE.iter().chain(&REOPEN).chain(&FINISH);
    keys.find(|(name, _)| *name == choice)
        .map_or(choice, |(_, caption)| caption)
}

/// Goes in the ID around an item's answers. GPUI matches a release to its press by ID, so without
/// it a press held while the document changes could answer a different item.
fn asking(item: &Item, option: &str) -> String {
    format!("{}\0{}\0{option}", item.key, item.title)
}

pub fn answer_option(
    id: impl Into<gpui::ElementId>,
    key: String,
    label: String,
    recommendation: String,
    selected: bool,
) -> Control {
    let style = if selected { SELECTED } else { STANDARD };
    Control::feature(id, format!("{key}. {label}"))
        .hovered(gpui::rgba(ANSWER_TINT))
        .quiet_when(selected)
        .content(|el| {
            el.h_auto()
                .min_h(units(50.))
                .w_full()
                .py(units(12.))
                .px(units(14.))
                .aria_selected(selected)
                .justify_start()
                .whitespace_normal()
                .when(selected, |d| d.bg(rgb(SELECTION)))
        })
        .drawn(move |held, _, _| {
            let mut caption = column()
                .flex_1()
                .min_w_0()
                .gap(units(4.))
                .child(PROSE.apply(div()).child(label));
            if !recommendation.is_empty() {
                caption = caption.child(
                    secondary()
                        .line_height(units(19.))
                        .child(format!("Recommended · {recommendation}")),
                );
            }
            let tile = mono(row())
                .flex_none()
                .size(units(KEY_SMALL))
                .justify_center()
                .rounded(units(RADIUS))
                .relative()
                .top(units(style.depth * held.drop))
                .bg(rgb(style.face))
                .shadow(vec![gpui::BoxShadow::new(
                    px(0.),
                    px(style.depth * (1. - held.drop)),
                    rgb(style.edge).into(),
                )])
                .text_color(rgb(style.label))
                .child(key);
            row().w_full().gap(units(14.)).child(tile).child(caption)
        })
}
pub fn task_row(
    id: impl Into<gpui::ElementId>,
    label: String,
    detail: String,
    pull: Option<&Reference>,
    selected: bool,
    task: ui::TaskState,
) -> Control {
    let name = match task {
        ui::TaskState::Done => format!("Done · {label}"),
        ui::TaskState::Skipped => format!("{} · {label}", strings::NOT_NEEDED),
        ui::TaskState::Open => label.clone(),
    };
    let open = matches!(task, ui::TaskState::Open);
    let description = pull
        .map(Reference::label)
        .into_iter()
        .chain(Some(detail.clone()).filter(|detail| !detail.is_empty()))
        .collect::<Vec<_>>()
        .join(" · ");
    Control::feature(id, name).content(|el| {
        el.h_auto()
            .min_h(units(if open { 44. } else { 34. }))
            .w_full()
            .py(units(4.))
            .pl(units(13. - (TASK_BOX - 16.) / 2.))
            .pr(units(14.))
            .justify_start()
            .whitespace_normal()
            .aria_selected(selected)
            .gap(units(13.))
            .child(
                PROSE
                    .apply(div())
                    .flex_1()
                    .min_w_0()
                    .line_height(units(21.))
                    .text_color(rgb(if open { STANDARD.label } else { QUIET }))
                    .when(open && selected, |d| {
                        d.font_weight(FontWeight::SEMIBOLD).text_color(rgb(BRIGHT))
                    })
                    .when(matches!(task, ui::TaskState::Done), |d| d.line_through())
                    .child(label),
            )
            .when(!description.is_empty(), |d| d.aria_description(description))
            .children(pull.map(|pull| pull.caption().flex_none().max_w(gpui::relative(0.45))))
            .when(!detail.is_empty(), |d| {
                d.child(
                    small()
                        .max_w(gpui::relative(0.45))
                        .truncate()
                        .text_color(rgb(DIM))
                        .child(detail),
                )
            })
    })
}
pub fn finding_row(
    id: impl Into<gpui::ElementId>,
    key: String,
    title: String,
    impact: Option<&'static str>,
    caption: &'static str,
) -> Control {
    let description = impact
        .into_iter()
        .chain(Some(caption).filter(|caption| !caption.is_empty()))
        .collect::<Vec<_>>()
        .join(" · ");
    Control::feature(id, format!("{key}    {title}")).content(|el| {
        let tooltip: gpui::SharedString = title.clone().into();
        el.w_full()
            .h(units(36.))
            .px(units(14.))
            .gap(units(10.))
            .tip(tooltip)
            .child(
                BODY.apply(mono(div()))
                    .flex_none()
                    .min_w(units(24.))
                    .text_color(rgb(DIM))
                    .child(key),
            )
            .child(
                PROSE
                    .apply(div())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(!caption.is_empty(), |d| d.text_color(rgb(QUIET)))
                    .child(title),
            )
            .when(!description.is_empty(), |d| d.aria_description(description))
            .children(impact.map(|impact| secondary().flex_none().child(impact)))
            .when(!caption.is_empty(), |d| {
                d.child(
                    BODY.apply(div())
                        .flex_none()
                        .text_color(rgb(if caption == "Accepted" {
                            ACCENT_TEXT
                        } else {
                            DIM
                        }))
                        .child(caption),
                )
            })
            .child(icon(Icon::Right, QUIET).size(units(13.)))
    })
}
