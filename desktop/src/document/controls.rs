use super::*;
use crate::{
    artifacts::{Item, Kind},
    field::Field,
    pane::FieldInput,
    ui::Found,
};

const INDEX_ROWS: f32 = 4.;
const INDEX_GAP: f32 = 5.;
/// The column that names a finding's details.
pub(super) const DETAIL_NAME: f32 = 96.;

impl Reader {
    pub(super) fn pointed(&self, line: usize) -> bool {
        let doc = &self.source.doc;
        doc.line > 0 && (doc.line..=doc.to.max(doc.line)).contains(&(line as i32 + 1))
    }
    /// An audit that is broken or half written has no findings either, so it needs a summary
    /// and no problems to be a good result.
    fn nothing_to_fix(&self) -> bool {
        let source = &self.source;
        source.artifact.items.is_empty()
            && source.artifact.title_line.is_some()
            && source.doc.problems.is_empty()
            && !source.summary.is_empty()
    }
    /// Whether a finding's detail says something its heading does not.
    fn shows_detail(&self, item: &Item, field: &crate::artifacts::Field) -> bool {
        match field.name.as_str() {
            "Tell" => !self.source.doc.by_section,
            "Impact" => item.impact.is_none(),
            _ => field.detail(),
        }
    }
}
impl DocumentPane {
    /// An audit's title, what is left to decide and the first paragraph of its summary.
    fn audit_title(&self, id: &str, i: usize, margin: f32, cx: &mut Context<Self>) -> Div {
        let r = &self.workspace.readers[id];
        let items = &r.source.artifact.items;
        let left = items.iter().filter(|item| !item.answered()).count();
        let count = match (items.len(), left) {
            (0, _) => strings::NOTHING_TO_FIX.into(),
            (total, 0) => format!("All {total} decided"),
            (total, left) => format!("{left} of {total} to decide"),
        };
        let line = |i: usize, line| {
            let marks = Marks {
                hits: r.hits(i),
                active: r.matches.get(r.hit),
                selected: r.selection_on(i),
                ..Default::default()
            };
            self.page_row(id, i, &r.source.blocks[i], line, marks, cx)
        };
        let summary = r.source.summary.clone().map(|i| {
            div()
                .w_full()
                .child(line(i, PROSE.apply(div()).text_color(rgb(TEXT))))
                .child(self.workspace.measurement.line(id, &r.scroll, i))
        });
        column()
            .w_full()
            .px(units(margin))
            .gap(units(8.))
            .child(line(i, title()))
            .child(
                PROSE
                    .apply(div())
                    .when(items.is_empty(), |el| {
                        el.debug_selector(|| "nothing-to-fix".into())
                    })
                    .text_color(rgb(if left == 0 { GREEN } else { QUIET }))
                    .child(count),
            )
            .child(column().w_full().children(summary))
    }
    pub(super) fn document_control(&self, id: &str, control: Control, op: Op) -> ui::Action {
        let hash = self.workspace.readers[id].source.doc.hash.clone();
        self.bind(control, Intent::Review(id.into(), hash, op))
    }
    /// A key for each finding, which stays in place while the document scrolls.
    pub(super) fn finding_index(&self, id: &str, compact: bool) -> Option<Div> {
        let r = &self.workspace.readers[id];
        let count = r.source.artifact.items.len();
        if !self.selected(id) || r.structured() != Some(Kind::Audit) || count == 0 {
            return None;
        }
        let scroll = &r.pager.scroll;
        let mut numbers = row()
            .id("finding-index")
            .debug_selector(|| "finding-index".into())
            .w_full()
            .min_h_0()
            .max_h(units(
                INDEX_ROWS * (KEY_SMALL + KEY_DEPTH) + (INDEX_ROWS - 1.) * INDEX_GAP,
            ))
            .overflow_y_scroll()
            .track_scroll(scroll)
            .flex_wrap()
            .gap(units(INDEX_GAP));
        let mut findings: Vec<_> = r.source.artifact.items.iter().enumerate().collect();
        findings.sort_by_key(|(_, item)| (item.id.len(), &item.id, item.lines.start));
        let shown = findings
            .iter()
            .position(|(n, _)| !r.review.list && *n == r.review.index);
        let layout = (
            shown.map_or(0, |at| at + 1),
            count,
            self.inputs.width,
            self.inputs.controls.scale,
            compact,
        );
        if r.pager.layout.replace(Some(layout)) != Some(layout)
            && let Some(at) = shown
        {
            scroll.scroll_to_item(at);
        }
        for (n, item) in findings {
            let selected = !r.review.list && n == r.review.index;
            let lines = &r.source.lines;
            let span = lines[item.lines.start].span.start..lines[item.lines.end - 1].span.end;
            let missed = !r.matches.is_empty() && overlapping(&r.matches, &span).is_empty();
            let mut number = Control::finding_number(
                ("finding", n),
                item.id[1..].into(),
                selected,
                &item.saved.choice,
            );
            if selected && let Some(focus) = &r.review.focus {
                number = number.track(focus);
            }
            numbers = numbers.child(
                div()
                    .flex_none()
                    .when(missed, |d| d.opacity(0.38))
                    .child(self.document_control(id, number, Op::At(n)).reveal(scroll)),
            );
        }
        let margin = if compact { 12. } else { READING_MARGIN };
        Some(
            // In a short pane this gives way, so the answers below stay on screen.
            column()
                .w_full()
                .px(units(margin))
                .pt(units(4.))
                .pb(units(14.))
                .child(numbers),
        )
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
        let [title, note] = r
            .task(item)
            .unwrap_or_else(|| [item.title.as_str().into(), Found::default()]);
        let detail = if !note.matches.is_empty() {
            if open || answer.failure.is_none() {
                note
            } else {
                note.after(&format!("{} · ", strings::NOT_SAVED))
            }
        } else if open {
            Found::default()
        } else if answer.failure.is_some() {
            strings::NOT_SAVED.into()
        } else if answer.note.is_empty() && answer.choice == "skipped" {
            strings::NOT_NEEDED.into()
        } else {
            answer.note.into()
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
            title,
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
                let Some(label) = r.task_field(field) else {
                    continue;
                };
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
                        hits: r.hits(at),
                        active: r.matches.get(r.hit),
                        selected: r.selection_on(at),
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
                        .child(secondary().w(units(48.)).child(label))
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
        if n == 0 || a.items[n - 1].group != item.group {
            let (left, target) = a.group_target(a.group_range(n));
            let caption = if left == 0 {
                strings::DECIDED.into()
            } else {
                format!("{left} to decide")
            };
            let jump =
                Control::group_jump(("group", n), format!("{} · {caption}", item.group), caption);
            let group = a
                .sections
                .iter()
                .find(|s| s.title == item.group)
                .and_then(|s| Some(r.found(s.lines.start, &[&item.group])?.swap_remove(0)))
                .unwrap_or_else(|| item.group.as_str().into());
            body = body.child(
                row()
                    .flex_wrap()
                    .px(units(14.))
                    .pt(units(18.))
                    .child(tight(heading(SESSION)).child(group))
                    .child(self.document_control(id, jump, Op::Jump(target.unwrap()))),
            );
        }
        let failed = self.scope().showing(&r.source.doc, item).failure.is_some();
        let caption = match item.saved.choice.as_str() {
            _ if failed => strings::NOT_SAVED,
            choice => crate::answers::decision(choice),
        };
        let [number, title] = r
            .finding(item)
            .unwrap_or_else(|| [item.id.as_str().into(), item.title.as_str().into()]);
        let mut button = finding_row(
            ("review-line", i),
            number,
            title,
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
        let hits = r.hits(i);
        let hit = !hits.is_empty();
        let marks = || Marks {
            hits,
            active: r.matches.get(r.hit),
            selected: r.selection_on(i),
            ..Default::default()
        };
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
                if let Some(row) = self.screen_line(id, i, margin, mark, cx) {
                    return Some(row);
                }
                if kind != Kind::Spec || r.review.list || r.item().is_none() {
                    return self.diagram_line(id, i, compact);
                }
            }
            match kind {
                Kind::Todo => {
                    if r.renders_hits(i) {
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
                            let heading = if group.is_some() { div() } else { title() };
                            let line = self.page_row(
                                id,
                                i,
                                &r.source.blocks[i],
                                heading,
                                Marks {
                                    tight: group.is_some(),
                                    ..marks()
                                },
                                cx,
                            );
                            let block = if group.is_some() {
                                row()
                                    .flex_wrap()
                                    .min_h(units(26. + 28. + 4.))
                                    .pt(units(26.))
                                    .pb(units(4.))
                            } else {
                                column().items_start().pt(units(14.))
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
                                if group.is_none() {
                                    jump = jump.content(|el| {
                                        el.px_0()
                                            .text_size(units(PROSE.0))
                                            .line_height(units(PROSE.1))
                                            .when(n == 0, |el| el.text_color(rgb(GREEN)))
                                    });
                                }
                                self.document_control(id, jump, Op::Jump(target))
                                    .into_any_element()
                            } else {
                                PROSE
                                    .apply(div())
                                    .text_color(rgb(GREEN))
                                    .child(text)
                                    .into_any_element()
                            };
                            return Some(
                                marked(block)
                                    .w_full()
                                    .px(units(margin))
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
                        let open = index == n && !r.review.collapsed;
                        if i != item.lines.start {
                            if mark {
                                return None;
                            }
                            let field = item.fields.iter().find(|f| f.lines.contains(&i));
                            if !open || field.is_some_and(|f| r.task_field(f).is_some()) {
                                return hidden();
                            }
                            return self.diagram_line(id, i, compact);
                        }
                        r.task(item)?;
                        let card = self.task_card(id, n, open, cx);
                        return Some(
                            marked(column())
                                .px(units((margin - 14.).max(2.)))
                                .child(card)
                                .into_any_element(),
                        );
                    }
                }
                Kind::Audit if r.nothing_to_fix() => {
                    return if a.title_line == Some(i) && r.renders_hits(i) {
                        Some(self.audit_title(id, i, margin, cx).into_any_element())
                    } else {
                        hidden()
                    };
                }
                Kind::Spec | Kind::Audit if !a.items.is_empty() => {
                    if r.review.list {
                        if a.title_line == Some(i) && r.renders_hits(i) && !mark {
                            return Some(self.audit_title(id, i, margin, cx).into_any_element());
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
                        if mark
                            && i != item.lines.start
                            && item.answer_line != Some(i)
                            && !item.options.iter().any(|(line, _)| *line == i)
                        {
                            return None;
                        }
                        if i == item.lines.start {
                            let (number, title) = if kind == Kind::Audit {
                                let [number, title] = r.finding(item)?;
                                (number, title)
                            } else {
                                (Found::default(), r.found(i, &[&item.title])?.swap_remove(0))
                            };
                            let mut body = marked(column())
                                .px(units(margin))
                                .gap(units(7.))
                                .pt(units(if kind == Kind::Spec { 5. } else { 8. }));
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
                                                .child(number),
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
                                body.child(heading(READER_TITLE).child(title))
                                    .into_any_element(),
                            );
                        }
                        if kind == Kind::Audit {
                            if item.answer_line == Some(i) {
                                if mark || hit {
                                    return None;
                                }
                                if !item.fields.iter().any(|f| r.shows_detail(item, f)) {
                                    return hidden();
                                }
                                let open = r.review.reasons;
                                let label = if open {
                                    strings::HIDE_DETAILS
                                } else {
                                    strings::SHOW_DETAILS
                                };
                                let toggle = Control::button("why-finding", label, Button::Neutral)
                                    .size(ui::KeySize::Small)
                                    .content(|el| el.aria_expanded(open));
                                return Some(
                                    marked(row())
                                        .px(units(margin))
                                        .py(units(12.))
                                        .child(self.document_control(id, toggle, Op::Reasons))
                                        .into_any_element(),
                                );
                            }
                            let closed = !r.review.reasons
                                && item
                                    .answer_line
                                    .is_some_and(|at| !r.pointed(at) && r.hits(at).is_empty());
                            if !hit
                                && item.fields.iter().any(|f| {
                                    f.detail()
                                        && f.lines.contains(&i)
                                        && (closed || !r.shows_detail(item, f))
                                })
                            {
                                return hidden();
                            }
                        }
                        if let Some(field) = item.fields.iter().find(|f| f.lines.start == i) {
                            let span = r.source.lines[i].span.clone();
                            let raw = &doc.text[span.clone()];
                            let value = raw.split_once(':').unwrap().1.trim_start();
                            let split =
                                hits.partition_point(|hit| hit.start < span.end - value.len());
                            let (label, rest) = hits.split_at(split);
                            let caption = match field.name.as_str() {
                                "Proposed fix" => Some("Suggested fix".into()),
                                "Verdict" => Some("Reason".into()),
                                "Source" => Some("Found by".into()),
                                "Locations" | "Evidence" => None,
                                name => Some(r.colour(label, &[name])?.swap_remove(0)),
                            };
                            if !label.is_empty()
                                && caption
                                    .as_ref()
                                    .is_none_or(|c: &Found| c.matches.is_empty())
                            {
                                return None;
                            }
                            let body = column()
                                .w_full()
                                .px(units(margin))
                                .pt(units(match field.name.as_str() {
                                    "Evidence" => 5.,
                                    "Locations" => 9.,
                                    _ if field.detail() => 5.,
                                    _ => 14.,
                                }))
                                .pb(units(5.))
                                .gap(units(5.));
                            if field.name == "Locations" {
                                let paths: Vec<_> = value
                                    .split(',')
                                    .map(|s| s.trim().trim_matches('`'))
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                let mut keys = row().flex_wrap();
                                for (n, path) in r.colour(rest, &paths)?.into_iter().enumerate() {
                                    let op = Op::Locate(paths[n].into());
                                    let open = Control::location(("location", n), path);
                                    keys = keys.child(self.document_control(id, open, op));
                                }
                                return Some(body.child(keys).into_any_element());
                            }
                            let block = r.source.blocks[i].prose_from(span.end - value.len());
                            if !rest.iter().all(|hit| block.shows(hit, &doc.text)) {
                                return None;
                            }
                            let caption = caption.map(|caption| secondary().child(caption));
                            if field.detail() {
                                let text = secondary().text_color(rgb(TEXT));
                                let value = self.page_row(id, i, &block, text, marks(), cx);
                                return Some(
                                    body.child(
                                        row()
                                            .items_start()
                                            .gap_0()
                                            .children(
                                                caption
                                                    .map(|el| el.flex_none().w(units(DETAIL_NAME))),
                                            )
                                            .child(div().flex_1().min_w_0().child(value)),
                                    )
                                    .into_any_element(),
                                );
                            }
                            let ink = if field.name == "Behaviour risk" {
                                DIM
                            } else {
                                TEXT
                            };
                            let text = PROSE.apply(div()).text_color(rgb(ink));
                            let line = self.page_row(id, i, &block, text, marks(), cx);
                            return Some(body.children(caption).child(line).into_any_element());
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
                            let mut parts = r.found(i, &[caption, reason])?.into_iter();
                            let option = answer_option(
                                "answer-option",
                                letter.clone(),
                                parts.next().unwrap(),
                                parts.next().unwrap(),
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
                        if hit {
                            return None;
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
            .child(preview.clone().canvas("Add a note".into(), None))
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
            .frame(true, label, None, matches, input)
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
                choice => format!("You chose {}", choice_name(choice)),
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
pub(crate) fn choice_name(choice: &str) -> &str {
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
    label: Found,
    recommendation: Found,
    selected: bool,
) -> Control {
    let style = if selected { SELECTED } else { STANDARD };
    Control::feature(id, format!("{key}. {}", label.text))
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
            if !recommendation.text.is_empty() {
                caption = caption.child(
                    secondary()
                        .line_height(units(19.))
                        .child(recommendation.after("Recommended · ")),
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
    label: Found,
    detail: Found,
    pull: Option<&Reference>,
    selected: bool,
    task: ui::TaskState,
) -> Control {
    let name = match task {
        ui::TaskState::Done => format!("Done · {}", label.text),
        ui::TaskState::Skipped => format!("{} · {}", strings::NOT_NEEDED, label.text),
        ui::TaskState::Open => label.text.to_string(),
    };
    let open = matches!(task, ui::TaskState::Open);
    let description = pull
        .map(Reference::label)
        .into_iter()
        .chain(Some(detail.text.to_string()).filter(|detail| !detail.is_empty()))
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
            .when(!detail.text.is_empty(), |d| {
                d.child(
                    small()
                        .max_w(gpui::relative(0.45))
                        .when(!selected, |d| d.truncate())
                        .text_color(rgb(DIM))
                        .child(detail),
                )
            })
    })
}
pub fn finding_row(
    id: impl Into<gpui::ElementId>,
    key: Found,
    title: Found,
    impact: Option<&'static str>,
    caption: &'static str,
) -> Control {
    let description = impact
        .into_iter()
        .chain(Some(caption).filter(|caption| !caption.is_empty()))
        .collect::<Vec<_>>()
        .join(" · ");
    Control::feature(id, format!("{}    {}", key.text, title.text)).content(|el| {
        let tooltip = title.text.clone();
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
