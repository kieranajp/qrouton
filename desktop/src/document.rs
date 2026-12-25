mod controls;
mod diagrams;
mod footer;
mod review;
mod viewport;
use crate::artifacts::Artifact;
use crate::{
    commands::{Copied, Intent},
    session::View,
    strings,
    theme::*,
    ui::{self, ActionIcon, Button, Control},
    window::Workbench,
};
use gpui::{
    Context, Div, FontWeight, HighlightStyle, ListAlignment, ListOffset, ListState, MouseButton,
    Role, StyledText, div, list, prelude::*, px, rgb,
};
use qrouton_rpc::v1::Document;
pub(crate) use review::Op;
use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Body,
    Heading(u8),
    Code,
    Metadata,
    Added,
    Removed,
    Hunk,
    File,
}

struct Line {
    span: Range<usize>,
    style: Style,
    numbers: Option<(Option<usize>, Option<usize>)>,
}
struct Source {
    doc: Arc<Document>,
    lines: Vec<Line>,
    artifact: Artifact,
    files: usize,
    additions: usize,
    deletions: usize,
}

fn hunk_start(header: &str) -> Option<(usize, usize)> {
    let mut fields = header.strip_prefix("@@ ")?.split_whitespace();
    let number = |field: &str| field.split(',').next()?.parse().ok();
    Some((
        number(fields.next()?.strip_prefix('-')?)?,
        number(fields.next()?.strip_prefix('+')?)?,
    ))
}

impl Source {
    fn new(doc: Arc<Document>) -> Self {
        let mut lines = Vec::new();
        let (mut files, mut additions, mut deletions) = (0, 0, 0);
        let mut start = 0;
        let mut hunk = None;
        let artifact = Artifact::parse(&doc);
        for (i, s) in doc.text.split('\n').enumerate() {
            let line = s.trim_end_matches('\r');

            let mut numbers = None;
            let style = match doc.format.as_str() {
                "markdown" => {
                    if artifact.metadata.contains(&i) {
                        Style::Metadata
                    } else if artifact
                        .code
                        .get(artifact.code.partition_point(|r| r.end <= i))
                        .is_some_and(|r| r.contains(&i))
                    {
                        Style::Code
                    } else if let Some((prefix, _)) = line.split_once(' ')
                        && (1..=6).contains(&prefix.len())
                        && prefix.bytes().all(|c| c == b'#')
                    {
                        Style::Heading(prefix.len() as u8)
                    } else {
                        Style::Body
                    }
                }
                "diff" if line.starts_with("diff --git ") => {
                    files += 1;
                    hunk = None;
                    Style::File
                }
                "diff" if line.starts_with("@@") => {
                    hunk = hunk_start(line);
                    Style::Hunk
                }
                "diff" if hunk.is_some() && line.starts_with(['+', '-', ' ']) => {
                    let (old, new) = hunk.as_mut().unwrap();
                    let deleted = line.starts_with('-');
                    let added = line.starts_with('+');
                    numbers = Some(((!added).then_some(*old), (!deleted).then_some(*new)));
                    *old = old.saturating_add(usize::from(!added));
                    *new = new.saturating_add(usize::from(!deleted));
                    if added {
                        additions += 1;
                        Style::Added
                    } else if deleted {
                        deletions += 1;
                        Style::Removed
                    } else {
                        Style::Code
                    }
                }
                "diff"
                    if line.starts_with("+++ ")
                        || line.starts_with("--- ")
                        || line.starts_with("index ") =>
                {
                    Style::Metadata
                }
                _ => Style::Code,
            };
            lines.push(Line {
                span: start..start + line.len(),
                style,
                numbers,
            });
            start += s.len() + 1;
        }
        Self {
            doc,
            lines,
            artifact,
            files,
            additions,
            deletions,
        }
    }
}

fn overlapping<'a>(ranges: &'a [Range<usize>], span: &Range<usize>) -> &'a [Range<usize>] {
    let first = ranges.partition_point(|range| range.end <= span.start);
    let remaining = &ranges[first..];
    &remaining[..remaining.partition_point(|range| range.start < span.end)]
}

fn styled_line(
    text: &str,
    start: usize,
    code: &[Range<usize>],
    matches: &[Range<usize>],
    active: Option<&Range<usize>>,
    selection: &Range<usize>,
) -> StyledText {
    let local = |r: &Range<usize>| {
        r.start.saturating_sub(start)..r.end.saturating_sub(start).min(text.len())
    };
    let hits = matches.iter().map(|r| {
        let (ink, background) = if Some(r) == active {
            (ON_BLUE, BLUE)
        } else {
            (BRIGHT, MATCH)
        };
        (
            local(r),
            HighlightStyle {
                color: Some(rgb(ink).into()),
                background_color: Some(rgb(background).into()),
                ..Default::default()
            },
        )
    });
    let selected = local(selection);
    let code = code.iter().map(local).collect::<Vec<_>>();
    if selected.is_empty() {
        return crate::markdown::inline(text, &code, hits);
    }
    let mark = HighlightStyle {
        underline: Some(crate::markdown::underline()),
        ..Default::default()
    };
    let runs = gpui::combine_highlights(hits, [(selected, mark)]).map(|(range, mut style)| {
        if style.background_color.is_none() {
            style.background_color = Some(rgb(SELECTION).into());
            style.color = Some(rgb(BRIGHT).into());
            style.underline = None;
        }
        (range, style)
    });
    crate::markdown::inline(text, &code, runs)
}

pub struct Reader {
    review: review::Reading,
    drawings: crate::diagrams::Display,
    source: Rc<Source>,
    scroll: ListState,
    anchor: usize,
    end: usize,
    query: String,
    matches: Rc<Vec<Range<usize>>>,
    reveal_hit: Rc<Cell<Option<usize>>>,
    hit: usize,
    raw: bool,
}

impl Reader {
    pub fn new(doc: Arc<Document>) -> Self {
        let source = Rc::new(Source::new(doc));
        let scroll = ListState::new(source.lines.len(), ListAlignment::Top, px(80.));
        let mut reader = Self {
            review: review::Reading::first(&source.artifact),
            drawings: Default::default(),
            source,
            scroll,
            anchor: 0,
            end: 0,
            query: String::new(),
            matches: Default::default(),
            reveal_hit: Default::default(),
            hit: 0,
            raw: false,
        };
        reader.locate();
        reader
    }

    pub(crate) fn supported(&self) -> bool {
        let doc = &self.source.doc;
        !doc.deck && doc.format != "assets"
    }
    pub fn refresh(&mut self, doc: Arc<Document>) {
        let old = &self.source.doc;
        if Arc::ptr_eq(old, &doc) {
            return;
        }
        let jump = doc.focus != old.focus || doc.line != old.line || doc.to != old.to;
        if !jump
            && doc.source == old.source
            && !doc.hash.is_empty()
            && doc.hash == old.hash
            && doc.format == old.format
        {
            if let Some(source) = Rc::get_mut(&mut self.source) {
                source.doc = doc;
            } else {
                self.source = Rc::new(Source::new(doc));
            }
            return;
        }
        let top = self.scroll.logical_scroll_top();
        let query = std::mem::take(&mut self.query);
        let hit = self.hit;
        let raw = self.raw;
        let old_item = self.item().map(|item| item.key.clone());
        let mut review = std::mem::take(&mut self.review);
        let drawings = (doc.hash == old.hash).then(|| std::mem::take(&mut self.drawings));
        *self = Self::new(doc);
        if let Some(drawings) = drawings {
            self.drawings = drawings;
        }
        let a = &self.source.artifact;
        if let Some(key) = old_item {
            review.index = a
                .items
                .iter()
                .position(|item| item.key == key)
                .unwrap_or_default();
        } else {
            review.index = review.index.min(a.sections.len().saturating_sub(1));
        }
        self.review = review;
        if self.review.follow {
            self.review.index = self.progress();
        }
        self.raw = raw;
        self.set_query(&query);
        self.hit = hit.min(self.matches.len().saturating_sub(1));
        let advance = self.review.advance.take();
        if jump {
            self.locate()
        } else if let Some(hit) = self.matches.get(self.hit) {
            let line = self
                .source
                .lines
                .partition_point(|l| l.span.end <= hit.start);
            self.review.reveal(&self.source.artifact, line);
            self.reveal(line);
        } else if advance.as_ref() == Some(&self.source.doc.hash) && !self.review.list {
            self.after_save();
        } else if self.review.follow {
            if let Some(section) = self.source.artifact.sections.get(self.review.index) {
                self.reveal(section.lines.start);
            }
        } else {
            self.scroll.scroll_to(top)
        }
    }
    fn locate(&mut self) {
        let line = self.source.doc.line;
        if line > 0 {
            self.review
                .reveal(&self.source.artifact, (line - 1) as usize);
            self.reveal((line - 1) as usize)
        }
    }
    fn reveal(&self, line: usize) {
        self.scroll.scroll_to(ListOffset {
            item_ix: line.min(self.source.lines.len() - 1),
            offset_in_item: px(0.),
        });
    }
    pub fn page(&mut self, dir: f32) {
        self.scroll
            .scroll_by(self.scroll.viewport_bounds().size.height * dir * 0.85)
    }
    fn set_query(&mut self, query: &str) {
        self.query = query.into();
        self.hit = 0;
        self.reveal_hit.set(None);
        if Rc::get_mut(&mut self.matches).is_none() {
            self.matches = Rc::default();
        }
        let matches = Rc::make_mut(&mut self.matches);
        matches.clear();
        if !query.is_empty()
            && let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(query))
                .case_insensitive(true)
                .build()
        {
            matches.extend(pattern.find_iter(&self.source.doc.text).map(|m| m.range()));
        }
    }

    pub fn find(&mut self, query: &str, step: isize) {
        let changed = query != self.query;
        if changed {
            self.set_query(query);
        } else if step == 0 {
            return;
        }
        if !self.matches.is_empty() {
            self.hit = (self.hit as isize + step).rem_euclid(self.matches.len() as isize) as usize;
            let start = self.matches[self.hit].start;
            let line = self.source.lines.partition_point(|l| l.span.end <= start);
            self.review.reveal(&self.source.artifact, line);
            self.scroll.remeasure();
            let viewport = self.scroll.viewport_bounds();
            if self
                .scroll
                .bounds_for_item(line)
                .is_none_or(|b| b.top() >= viewport.bottom() || b.bottom() <= viewport.top())
            {
                self.reveal(line);
            }
            self.reveal_hit.set(Some(start));
        }
        if changed && matches!(self.source.doc.format.as_str(), "diff" | "markdown") {
            self.scroll.remeasure_items(0..self.source.lines.len());
        }
    }
    pub fn position(&self) -> (usize, usize) {
        (
            usize::from(!self.matches.is_empty()) + self.hit,
            self.matches.len(),
        )
    }
    pub fn selected(&self) -> &str {
        &self.source.doc.text[self.selection()]
    }
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.end)..self.anchor.max(self.end)
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.end = self.source.doc.text.len();
    }
    pub fn at(&mut self, offset: usize, start: bool) {
        if self.source.doc.text.is_char_boundary(offset) {
            if start {
                self.anchor = offset;
            }
            self.end = offset;
        }
    }
}

#[derive(Default)]
pub(crate) struct Workspace {
    measurement: viewport::Measurement,
    readers: HashMap<String, Reader>,
    companion: Option<String>,
    reading: Option<String>,
    dragging: bool,
    wide: bool,
}

impl Workspace {
    pub fn note_visible(&self, id: &str, key: &str) -> bool {
        self.readers
            .get(id)
            .and_then(Reader::item)
            .is_some_and(|item| item.key == key)
    }
    #[cfg(test)]
    pub(crate) fn reader_count(&self) -> usize {
        self.readers.len()
    }

    pub fn sync(&mut self, view: &View) {
        self.measurement.select(view);
        #[cfg(test)]
        crate::session::burst::count(|c| c.reconciliations += 1);
        let open = |id: &String| {
            view.surfaces
                .tabs
                .iter()
                .any(|t| t.kind == "document" && &t.id == id)
        };
        self.readers
            .retain(|id, _| open(id) && view.documents.contains_key(id));
        if self.companion.as_ref().is_some_and(|id| !open(id)) {
            self.companion = None;
        }
        for (id, doc) in &view.documents {
            if let Some(reader) = self.readers.get_mut(id) {
                reader.refresh(doc.clone());
            } else if open(id)
                && (view.selected_tab() == Some(id) || self.companion.as_ref() == Some(id))
            {
                self.readers.insert(id.clone(), Reader::new(doc.clone()));
            }
        }
    }

    pub fn layout(&mut self, view: &View, wide: bool) {
        self.wide = wide;
        if self.reading().is_some_and(|id| !self.visible(view, id)) {
            self.blur();
        }
    }

    pub fn visible(&self, view: &View, id: &str) -> bool {
        self.readers.get(id).is_some_and(Reader::supported)
            && (view.selected_tab() == Some(id) || self.comparison(view) == Some(id))
    }

    pub fn comparison_requested(&self, view: &View) -> bool {
        self.companion.as_deref().is_some_and(|id| {
            view.selected_tab()
                .is_some_and(|current| id != current && view.documents.contains_key(current))
        })
    }
    pub fn comparison(&self, view: &View) -> Option<&str> {
        self.companion
            .as_deref()
            .filter(|_| self.wide && self.comparison_requested(view))
    }

    fn compare(&mut self, id: &str) {
        self.companion = (self.companion.as_deref() != Some(id)).then(|| id.to_owned());
    }
    pub fn reading(&self) -> Option<&str> {
        self.reading.as_deref()
    }
    pub fn focus(&mut self, id: String) {
        self.reading = Some(id);
    }
    pub fn blur(&mut self) {
        self.reading = None;
        self.end_drag();
    }
    pub fn end_drag(&mut self) {
        self.dragging = false;
    }
    pub fn has_matches(&self, id: &str) -> bool {
        self.readers
            .get(id)
            .is_some_and(|reader| !reader.matches.is_empty())
    }
    pub fn find(&mut self, id: &str, query: &str, step: isize) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.find(query, step);
        }
    }
    pub fn copy(&self, id: &str, whole: bool) -> Option<&str> {
        let reader = self.readers.get(id)?;
        let text = reader.selected();
        if text.is_empty() {
            whole.then_some(reader.source.doc.text.as_str())
        } else {
            Some(text)
        }
    }
    pub fn select_all(&mut self, id: &str) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.select_all();
        }
    }
    pub fn page(&mut self, dir: f32) {
        if let Some(reader) = self
            .reading
            .as_ref()
            .and_then(|id| self.readers.get_mut(id))
        {
            reader.page(dir);
        }
    }
    pub fn toggle_patch(&mut self, id: &str) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.raw = !reader.raw;
            reader.scroll.remeasure();
        }
    }
}

impl Workbench {
    pub fn compare(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.visible_document(id) {
            self.workspace.compare(id);
            self.reconcile_documents(cx);
            cx.notify();
        }
    }

    pub(crate) fn can_toggle_patch(&self, id: &str) -> bool {
        self.visible_document(id)
            && self.editor.finding().is_none()
            && self.workspace.readers.get(id).is_some_and(|r| {
                let source = &r.source;
                source.doc.format == "diff" && source.files > 0 && source.doc.line == 0
            })
    }
    pub(crate) fn document(&self, id: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        let Some(reader) = self.workspace.readers.get(id) else {
            return div().flex_1().min_w_0().p_4().child(
                self.view.document_errors.get(id).map_or_else(
                    || "Loading document…".into(),
                    |error| format!("{error} {}", strings::UNSUPPORTED),
                ),
            );
        };
        let source = reader.source.clone();
        let doc = &source.doc;
        if !reader.supported() {
            return div().flex_1().min_w_0().p_4().child(strings::UNSUPPORTED);
        }
        let tab = self.view.surfaces.tabs.iter().find(|t| t.id == id).unwrap();
        let name = if doc.source.is_empty() {
            tab.label.clone()
        } else {
            doc.source.clone()
        };
        let held = self.workspace.companion.as_deref() == Some(id);
        let mut bar = row()
            .flex_none()
            .gap(units(KEY_GAP))
            .h(units(READER_HEADER))
            .pl(units(if compact { 12. } else { READING_MARGIN }))
            .pr(units(if compact { 12. } else { 34. }));
        if self.editor.finding() == Some(id) {
            bar = bar.child(ui::find_bar(
                self.search_box("Find", Some(reader.position()), cx),
                |control, action| {
                    let intent = match action {
                        ui::FindAction::Previous => Intent::Search(id.into(), -1),
                        ui::FindAction::Next => Intent::Search(id.into(), 1),
                        ui::FindAction::Close => Intent::EndFind(id.into()),
                    };
                    self.bind(control, intent, cx)
                },
            ));
        } else {
            if !tab.badge.is_empty() {
                bar = bar.child(tag(&tab.badge));
            } else if let Some(kind) = doc.kind.as_deref().filter(|s| !s.is_empty()) {
                bar = bar.child(tag(kind));
            }
            let copy_id = id.to_owned();
            let find_id = id.to_owned();
            let keep = id.to_owned();
            bar = bar
                .child(
                    LABEL
                        .apply(mono(small()))
                        .text_color(rgb(QUIET))
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .id("document-source")
                        .child(name.clone())
                        .tooltip(move |_, cx| cx.new(|_| ui::Tooltip(name.clone().into())).into()),
                )
                .child(self.bind(
                    Control::icon("find", "Find in document", ActionIcon::Find, None),
                    Intent::Find(find_id),
                    cx,
                ))
                .child(self.bind(
                    Control::icon(
                        "compare",
                        if held {
                            "Remove comparison"
                        } else {
                            "Keep beside another document"
                        },
                        ActionIcon::Split(held),
                        None,
                    ),
                    Intent::Compare(keep),
                    cx,
                ))
                .child(
                    self.bind(
                        Control::feedback(
                            "copy-document",
                            strings::COPY,
                            "Copied",
                            matches!(&self.copied, Some((Copied::Document(doc), _)) if doc == id),
                        )
                        .size(ui::KeySize::Small),
                        Intent::Copy(copy_id),
                        cx,
                    ),
                );
        }
        let mut body = column()
            .flex_1()
            .overflow_hidden()
            .id(format!("document-{id}"))
            .role(Role::Document)
            .aria_label(tab.label.clone())
            .child(bar);
        let patch = doc.format == "diff";
        let raw = reader.raw || doc.line > 0 || source.files == 0;
        if patch {
            let toggle = id.to_owned();
            let count = match source.files {
                0 => "Patch".into(),
                1 => "1 file".into(),
                n => format!("{n} files"),
            };
            body = body.child(
                row()
                    .flex_none()
                    .h(units(40.))
                    .px(units(if compact { 10. } else { READING_MARGIN }))
                    .pb(units(10.))
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(count))
                    .child(
                        div()
                            .text_color(rgb(GREEN))
                            .child(format!("+{}", source.additions)),
                    )
                    .child(
                        div()
                            .text_color(rgb(RED))
                            .child(format!("−{}", source.deletions)),
                    )
                    .child(div().flex_1())
                    .when(self.can_toggle_patch(id), |d| {
                        d.child(self.bind(
                            Control::button(
                                "patch",
                                if raw { "Files" } else { "Raw patch" },
                                Button::Neutral,
                            ),
                            Intent::Patch(toggle),
                            cx,
                        ))
                    }),
            );
        }
        if held && self.workspace.comparison(&self.view).is_none() {
            body = body.child(
                small()
                    .px_4()
                    .pb_2()
                    .child("Kept for comparison. Open another document in a wide window."),
            );
        }
        let selection = reader.selection();
        let hits = reader.matches.clone();
        let active = reader.hit;
        let reveal = reader.reveal_hit.clone();
        let id = id.to_owned();
        let entity = cx.weak_entity();
        let scroll = reader.scroll.clone();
        let footer = self.review_footer(&id, compact, cx);
        let markdown = doc.format == "markdown";
        let observer = (markdown && self.view.selected_tab() == Some(&id))
            .then(|| viewport::observe(id.clone(), cx));
        let target = id.clone();
        let render = cx.processor(move |this, i, _, cx| this.review_line(&target, i, compact, cx));
        let contents = list(scroll, move |i, window, cx| {
            if markdown && let Some(el) = render(i, window, cx) {
                return el;
            }
            let line = &source.lines[i];
            let span = &line.span;
            let full = &source.doc.text[span.clone()];
            let matches = overlapping(&hits, span);
            let mut text = full;
            if patch && !raw && matches.is_empty() {
                if line.style == Style::Metadata
                    || (line.style == Style::Hunk && hunk_start(text).is_some())
                {
                    return div().h(units(0.)).into_any_element();
                }
                if line.style == Style::File
                    && let Some((_, path)) = text.split_once(" b/")
                {
                    text = path;
                }
            }
            if let Style::Heading(level) = line.style {
                let prefix = level as usize + 1;
                if matches
                    .first()
                    .is_none_or(|m| m.start >= span.start + prefix)
                {
                    text = &full[prefix..];
                }
            }
            let start = span.end - text.len();
            let n = (i + 1) as i32;
            let doc = &source.doc;
            let marked = doc.line > 0 && n >= doc.line && n <= doc.to.max(doc.line);
            if doc.format == "markdown" && text.is_empty() && !marked {
                return div().h(units(10.)).into_any_element();
            }
            let first = marked && n == doc.line;
            let last = marked && n == doc.to.max(doc.line);
            let markdown = doc.format == "markdown";
            let margin = if compact { 12. } else { READING_MARGIN };
            let mut row = div().w_full().flex().items_start().min_h(units(CODE.1));
            let mut content = div().flex_1().min_w_0();
            content = match line.style {
                Style::Body => PROSE.apply(content),
                Style::Heading(level) => crate::markdown::heading(content, level).py(units(GAP)),
                _ if !patch && !markdown => TERMINAL.apply(mono(content)),
                _ => CODE.apply(mono(content)),
            };
            if patch {
                row = row.px(units(if compact { 8. } else { 14. }));
                if !raw {
                    row = row.bg(rgb(WELL));
                    if let Some((old, new)) = line.numbers {
                        let gutter = |num: Option<usize>| {
                            LABEL
                                .apply(mono(div()))
                                .flex_none()
                                .min_w(units(if compact { 21. } else { 30. }))
                                .text_right()
                                .mr(units(GAP))
                                .text_color(rgb(QUIET))
                                .child(num.map_or_else(String::new, |n| n.to_string()))
                        };
                        row = row.child(gutter(old)).child(gutter(new));
                    }
                }
            } else {
                let width = if compact { 24. } else { 30. };
                row = row.pr(units(margin)).child(
                    SIDEBAR
                        .apply(mono(div()))
                        .flex_none()
                        .min_w(units(width))
                        .text_right()
                        .mr(units(if compact { 8. } else { READING_MARGIN - width }))
                        .text_color(rgb(QUIET))
                        .when(marked, |d| {
                            d.bg(rgb(GOLD))
                                .text_color(rgb(ON_TAG))
                                .font_weight(FontWeight::BOLD)
                                .pr(units(4.))
                                .h_full()
                        })
                        .when(matches!(line.style, Style::Heading(_)), |d| {
                            d.pt(units(GAP))
                        })
                        .child(n.to_string()),
                );
            }
            row = match line.style {
                Style::File => row
                    .bg(rgb(SHELL))
                    .py(units(8.))
                    .border_b_1()
                    .border_color(rgb(LINE)),
                Style::Added => row.bg(rgb(GREEN).opacity(0.10)),
                Style::Removed => row.bg(rgb(RED).opacity(0.10)),
                Style::Hunk => row.bg(rgb(WELL)).text_color(rgb(ACCENT_TEXT)).py(units(4.)),
                Style::Metadata => row.text_color(rgb(DIM)),
                Style::Code if markdown => row.bg(rgb(WELL)),
                _ => row,
            };
            if marked {
                row = row
                    .bg(rgb(POINTED))
                    .text_color(rgb(BRIGHT))
                    .when(first, |d| {
                        d.mt(units(16.)).pt(units(12.)).child(
                            CAPTION
                                .apply(div())
                                .absolute()
                                .right(units(12.))
                                .top(units(-12.))
                                .px(units(8.))
                                .py(units(2.))
                                .rounded(units(2.))
                                .bg(rgb(GOLD))
                                .text_color(rgb(ON_TAG))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Agent pointed here"),
                        )
                    })
                    .when(last, |d| {
                        d.pb(units(10.))
                            .border_b(units(STRONG_DEPTH))
                            .border_color(rgb(GOLD))
                            .mb(units(12.))
                    });
            }
            let visible = start..span.end;
            let code = overlapping(&source.artifact.inline_code, &visible);
            let styled = styled_line(text, start, code, matches, hits.get(active), &selection);
            let layout = styled.layout().clone();
            content = content.child(styled);
            if let Some(offset) = reveal.get().filter(|pos| visible.contains(pos)) {
                let reveal = reveal.clone();
                let layout = layout.clone();
                content = content.child(
                    gpui::canvas(
                        move |_, window, _| {
                            if reveal.take() == Some(offset)
                                && let Some(point) = layout.position_for_index(offset - start)
                            {
                                window.request_autoscroll(gpui::Bounds::new(
                                    point,
                                    gpui::size(px(1.), pixels(window, TITLE.1)),
                                ));
                            }
                        },
                        |_, _, _, _| (),
                    )
                    .absolute()
                    .inset_0(),
                );
            }
            let parent = entity.clone();
            let target = id.clone();
            let event = move |p, begin: bool, window: &mut gpui::Window, cx: &mut gpui::App| {
                let offset = start + layout.index_for_position(p).unwrap_or_else(|i| i);
                let _ = parent.update(cx, |this, cx| {
                    if this.composing()
                        || !this.visible_document(&target)
                        || !begin
                            && !(this.workspace.dragging
                                && this.workspace.reading() == Some(&target))
                    {
                        return;
                    }
                    if begin {
                        this.dismiss(cx);
                        this.focus.focus(window, cx);
                        this.workspace.focus(target.clone());
                        this.workspace.dragging = true;
                    }
                    if let Some(reader) = this.workspace.readers.get_mut(&target) {
                        reader.at(offset, begin);
                    }
                    cx.notify();
                });
            };
            let down = event.clone();
            let right = entity.clone();
            let target = id.clone();
            row.id(("line", i))
                .debug_selector(|| format!("document-{id}-{i}"))
                .cursor(gpui::CursorStyle::IBeam)
                .role(if matches!(line.style, Style::Heading(_)) {
                    Role::Heading
                } else {
                    Role::Paragraph
                })
                .when(marked, |d| d.aria_description("Agent pointed here"))
                .aria_label(text.to_owned())
                .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                    down(e.position, true, w, cx)
                })
                .on_mouse_move(move |e, w, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        event(e.position, false, w, cx)
                    }
                })
                .on_mouse_down(MouseButton::Right, move |e, _, cx| {
                    let _ = right.update(cx, |this, cx| {
                        if this.composing() || !this.visible_document(&target) {
                            return;
                        }
                        this.dismiss(cx);
                        this.workspace.focus(target.clone());
                        this.edit_menu(e.position, cx)
                    });
                })
                .child(content)
                .into_any_element()
        })
        .flex_1()
        .min_h_0()
        .w_full();
        div()
            .flex()
            .flex_1()
            .when(patch, |d| d.flex_grow(1.3))
            .min_w_0()
            .child(
                body.child(contents.when(patch && !compact, |d| d.px(units(30.))))
                    .children(observer)
                    .children(footer),
            )
    }
}

#[test]
fn diff_gutters_use_old_lines_for_removals_and_restart_at_each_hunk() {
    let source=Source::new(Arc::new(Document{
        format:"diff".into(),
        text:"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -40,2 +41,2 @@ fn\n context\n--- removed\n+++ added\n@@ -2 +7 @@\n+more".into(),
        ..Default::default()
    }));
    assert_eq!(
        (source.files, source.additions, source.deletions),
        (1, 2, 1)
    );
    assert_eq!(
        source
            .lines
            .iter()
            .filter_map(|line| line.numbers)
            .collect::<Vec<_>>(),
        [
            (Some(40), Some(41)),
            (Some(41), None),
            (None, Some(42)),
            (None, Some(7))
        ]
    );
}

#[test]
fn epoch_only_reload_keeps_selection_find_and_scroll() {
    let doc = Document {
        hash: "same".into(),
        text: "one\ntwo\nthree".into(),
        ..Default::default()
    };
    let mut reader = Reader::new(Arc::new(doc.clone()));
    reader.set_query("one");
    reader.select_all();
    reader.reveal(2);
    let top = reader.scroll.logical_scroll_top();
    reader.refresh(Arc::new(Document {
        viewport_epoch: 2,
        ..doc
    }));
    assert_eq!(reader.selected(), "one\ntwo\nthree");
    assert_eq!(reader.query, "one");
    assert_eq!(reader.scroll.logical_scroll_top().item_ix, top.item_ix);
    assert_eq!(reader.source.doc.viewport_epoch, 2);
}
