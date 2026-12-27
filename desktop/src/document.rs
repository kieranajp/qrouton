mod diff;
use crate::markdown::{Block, Marks, Page};
pub(crate) use diff::Patch;
mod controls;
pub use controls::{answer_option, finding_row, task_row};
pub use screens::chapter;
mod diagrams;
mod footer;
mod review;
mod screens;
mod viewport;
use crate::artifacts::{Artifact, Screen};
use crate::{
    commands::{Copied, Intent, Popup},
    session::View,
    strings,
    theme::*,
    ui::{self, ActionIcon, Button, Control},
    window::Workbench,
};
use gpui::{
    Context, Div, FontWeight, ListAlignment, ListOffset, ListState, MouseButton, Role, div, list,
    prelude::*, px, rgb,
};
use qrouton_rpc::v1::Document;
pub(crate) use review::Op;
use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Body,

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
    blocks: Vec<Block>,
    decision_details: Vec<String>,
    decision_count: usize,
    files: Vec<diff::File>,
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
        let (mut additions, mut deletions) = (0, 0);
        let mut start = 0;
        let mut hunk = None;
        let artifact = Artifact::parse(&doc);
        for s in doc.text.split('\n') {
            let line = s.trim_end_matches('\r');

            let mut numbers = None;
            let style = match doc.format.as_str() {
                "markdown" => Style::Body,
                "diff" if line.starts_with("diff --git ") => {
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
        let blocks = if doc.format == "markdown" {
            crate::markdown::parse(&doc.text, false)
        } else {
            Vec::new()
        };
        let mut decision_count = 0;
        let decision_details = artifact
            .decisions
            .iter()
            .map(|d| {
                if let Some(i) = d.chosen {
                    decision_count += 1;
                    return blocks[i].cells.first().map_or_else(String::new, |cell| {
                        cell.text.trim_start_matches("Chosen:").trim().to_owned()
                    });
                }
                if !d.key.is_empty() {
                    decision_count += 1;
                    return String::new();
                }
                let statements = d
                    .lines
                    .clone()
                    .skip(1)
                    .filter_map(|i| blocks[i].strong_start())
                    .collect::<Vec<_>>();
                decision_count += statements.len().max(1);
                statements.join("\n")
            })
            .collect();
        let files = diff::files(&doc.text, &lines);
        Self {
            blocks,
            decision_details,
            decision_count,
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

pub struct Reader {
    review: review::Reading,
    pager: footer::Pager,
    drawings: crate::diagrams::Display,
    source: Rc<Source>,
    scroll: ListState,
    anchor: Range<usize>,
    end: Range<usize>,
    query: String,
    matches: Rc<Vec<Range<usize>>>,
    reveal_hit: Rc<Cell<Option<usize>>>,
    hit: usize,
    raw: bool,
    collapsed: std::collections::HashSet<usize>,
}

impl Reader {
    fn source_line(&self, slot: usize) -> usize {
        if self.review.list
            && !self.review.plain
            && let Ok(n) = self.source.artifact.list_lines.binary_search(&slot)
        {
            let a = &self.source.artifact;
            a.screens
                .get(n)
                .map_or_else(|| a.items[n].lines.start, |&page| a.range(page).start)
        } else {
            slot
        }
    }
    pub fn new(doc: Arc<Document>) -> Self {
        let source = Rc::new(Source::new(doc));
        let scroll = ListState::new(source.lines.len(), ListAlignment::Top, px(80.));
        let mut reader = Self {
            review: review::Reading::first(&source.artifact),
            pager: Default::default(),
            drawings: Default::default(),
            source,
            scroll,
            anchor: 0..0,
            end: 0..0,
            query: String::new(),
            matches: Default::default(),
            reveal_hit: Default::default(),
            hit: 0,
            raw: false,
            collapsed: Default::default(),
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
        if doc.source != old.source || doc.kind != old.kind {
            *self = Self::new(doc);
            return;
        }
        let jump = doc.focus != old.focus || doc.line != old.line || doc.to != old.to;
        if !jump && !doc.hash.is_empty() && doc.hash == old.hash && doc.format == old.format {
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
        let reading_page = !self.review.list && !self.review.plain && self.screen().is_some();
        let mut relocated = None;
        let old_source = self.source.clone();
        let before = &old_source.artifact;
        let mut review = std::mem::take(&mut self.review);
        let drawings = (doc.hash == old.hash).then(|| std::mem::take(&mut self.drawings));
        *self = Self::new(doc);
        if let Some(drawings) = drawings {
            self.drawings = drawings;
        }
        let a = &self.source.artifact;
        if !before.screens.is_empty() {
            if let Some(&screen) = before.screens.get(review.index)
                && let Some(n) = a
                    .screens
                    .iter()
                    .position(|&p| before.same_screen(screen, a, p))
            {
                review.index = n;
            } else {
                review.list = true;
                review.advance = None;
                review.index = 0;
            }
        } else if before.kind == Some(crate::artifacts::Kind::Research) {
            review.expanded = review
                .expanded
                .iter()
                .filter_map(|&n| {
                    a.sections.iter().enumerate().position(|(i, _)| {
                        before.same_screen(Screen::Section(n), a, Screen::Section(i))
                    })
                })
                .collect();
        } else if let Some(old) = before.items.get(review.index) {
            if let Some(n) = a
                .items
                .iter()
                .position(|item| item.key == old.key && item.title == old.title)
            {
                let item = &a.items[n];
                if review.list && review.focus.is_some() {
                    relocated = a.list_lines.get(n).copied();
                } else if !review.list && !review.collapsed && item.lines.start != old.lines.start {
                    relocated = Some(item.lines.start);
                }
                review.index = n;
            } else {
                let plain = review.plain;
                review = review::Reading::first(a);
                review.plain = plain;
                if let Some(n) = a.items.iter().position(|i| i.group == old.group) {
                    review.collapsed = true;
                    review.index = n;
                    relocated = a.list_lines.get(n).copied().or_else(|| {
                        a.sections
                            .iter()
                            .find(|s| s.lines.contains(&a.items[n].lines.start))
                            .map(|s| s.lines.start)
                    });
                }
                relocated.get_or_insert(0);
            }
        } else {
            review.index = review.index.min(a.sections.len().saturating_sub(1));
        }
        self.review = review;
        if self.review.follow {
            if let Some(n) = self.progress() {
                self.review.index = n;
                self.review.list = false;
            } else {
                self.review.follow = false;
            }
        }
        self.raw = raw;
        self.set_query(&query);
        self.hit = hit.min(self.matches.len().saturating_sub(1));
        if jump {
            self.locate()
        } else if let Some(hit) = self.matches.get(self.hit) {
            let line = self
                .source
                .lines
                .partition_point(|l| l.span.end <= hit.start);
            self.reveal_hit.set(Some(hit.start));
            self.show_file(line);
            self.review.reveal(&self.source.artifact, line);
            self.reveal(line);
        } else if let Some(line) = relocated
            && !self.review.plain
        {
            self.reveal(line);
        } else if reading_page && self.review.list {
            self.reveal(0);
        } else if self.review.follow {
            let a = &self.source.artifact;
            if let Some(&screen) = a.screens.get(self.review.index) {
                self.reveal(a.range(screen).start);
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
            self.show_file(line);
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
        let (left, right) = if self.anchor.end <= self.end.end {
            (&self.anchor, &self.end)
        } else {
            (&self.end, &self.anchor)
        };
        left.end..right.start.max(left.end)
    }
    pub fn select_all(&mut self) {
        self.anchor = 0..0;
        self.at(self.source.doc.text.len(), false);
    }
    pub fn at(&mut self, offset: usize, start: bool) {
        self.drag_to(offset..offset, start);
    }
    fn drag_to(&mut self, edge: Range<usize>, start: bool) {
        let text = &self.source.doc.text;
        if text.is_char_boundary(edge.start) && text.is_char_boundary(edge.end) {
            if start {
                self.anchor = edge.clone();
            }
            self.end = edge;
        }
    }
}

pub(crate) struct ReaderController {
    pub view: gpui::Entity<DocumentPane>,
    workspace: Rc<std::cell::RefCell<Workspace>>,
}

pub(crate) struct DocumentPane {
    owner: gpui::WeakEntity<Workbench>,
    workspace: Rc<std::cell::RefCell<Workspace>>,
}

impl ReaderController {
    pub fn new(cx: &mut Context<Workbench>) -> Self {
        let main = cx.entity();
        let workspace = Rc::new(std::cell::RefCell::new(Workspace::default()));
        let view = cx.new(|cx: &mut Context<DocumentPane>| {
            cx.observe(&main, |_, window, cx| {
                if window.read(cx).view.selected_kind() == "document" {
                    cx.notify();
                }
            })
            .detach();
            DocumentPane {
                owner: main.downgrade(),
                workspace: workspace.clone(),
            }
        });
        Self { view, workspace }
    }

    pub fn query<T>(&self, action: impl FnOnce(&Workspace) -> T) -> T {
        action(&self.workspace.borrow())
    }
    pub fn update<T>(&self, action: impl FnOnce(&mut Workspace) -> T) -> T {
        action(&mut self.workspace.borrow_mut())
    }
}

impl Render for DocumentPane {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner
            .update(cx, |main, cx| {
                let mut docs = div().flex().size_full().min_h_0().min_w_0();
                let workspace = self.workspace.borrow();
                workspace.measurement.begin();
                let comparison = workspace.comparison(&main.view);
                if let Some(id) = comparison {
                    docs = docs
                        .child(main.document(id, true, cx))
                        .child(div().w(units(1.)).bg(rgb(LINE)));
                }
                if let Some(selected) = main.view.selected_tab() {
                    docs = docs.child(main.document(
                        selected,
                        comparison.is_some() || main.work_width() < 500.,
                        cx,
                    ));
                }
                docs
            })
            .unwrap_or_else(|_| div())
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
    pub fn cancel_advance(&mut self) {
        for r in self.readers.values_mut() {
            r.review.advance = None;
        }
    }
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
            view.surfaces.tabs.iter().any(|t| {
                t.kind == "document"
                    && &t.id == id
                    && t.format != "assets"
                    && view.documents.get(id).is_none_or(|d| d.format != "assets")
            })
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

    pub(crate) fn kept(&self, id: &str) -> bool {
        self.companion.as_deref() == Some(id)
    }

    pub fn comparison_requested(&self, view: &View) -> bool {
        self.companion.as_deref().is_some_and(|id| {
            view.selected_tab()
                .is_some_and(|current| id != current && self.readers.contains_key(current))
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
    pub fn selection(&self, id: &str) -> Option<&str> {
        let text = self.readers.get(id)?.selected();
        (!text.is_empty()).then_some(text)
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
    pub fn code(&self, id: &str, i: usize) -> Option<&str> {
        self.readers.get(id)?.source.blocks.get(i)?.copy.as_deref()
    }
}
pub(crate) fn path(doc: &Document) -> &str {
    if doc.path.is_empty() {
        &doc.source
    } else {
        &doc.path
    }
}

fn short_path(path: &str) -> String {
    let mut parts = path.rsplitn(3, '/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(file), Some(folder), Some(_)) if !folder.is_empty() => format!("…/{folder}/{file}"),
        _ => path.to_owned(),
    }
}

const PATCH_GROW: f32 = 1.3;

impl Workbench {
    pub fn compare(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.visible_document(id) {
            self.reader.workspace.borrow_mut().compare(id);
            self.reconcile_documents(cx);
            cx.notify();
        }
    }

    pub(crate) fn can_toggle_patch(&self, id: &str) -> bool {
        self.visible_document(id)
            && self.editor.finding().is_none()
            && self
                .reader
                .workspace
                .borrow()
                .readers
                .get(id)
                .is_some_and(|r| {
                    let source = &r.source;
                    source.doc.format == "diff" && !source.files.is_empty() && source.doc.line == 0
                })
    }
    pub(crate) fn document(&self, id: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        self.count_draw(|counts| counts.reader += 1);
        let workspace = self.reader.workspace.borrow();
        let Some(reader) = workspace.readers.get(id) else {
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
        let title = crate::tabs::tab_name(&self.view, tab);
        let path = path(doc);
        let name = if path.is_empty() && tab.label.is_empty() {
            "Untitled".to_string()
        } else if path.is_empty() {
            tab.label.clone()
        } else {
            path.to_owned()
        };
        let held = self.reader.workspace.borrow().kept(id);
        let mut bar = row()
            .id(format!("toolbar-{}\0{}", doc.source, doc.path))
            .flex_none()
            .gap(units(if compact { KEY_GAP } else { MAIN_GAP }))
            .h(units(READER_HEADER))
            .pt(units(6.))
            .px(units(if compact { 12. } else { READING_MARGIN }));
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
            bar = bar.child(title.icon.render(false));
            let copied_path = matches!(&self.copied,Some((Copied::Path(target),_)) if target==id);
            let copied = matches!(&self.copied,Some((Copied::Document(target),_)) if target==id);
            let target = id.to_owned();
            bar = bar
                .child(
                    CODE.apply(mono(div()))
                        .text_color(rgb(QUIET))
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_start()
                        .id("document-source")
                        .debug_selector(|| format!("document-source-{id}"))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                                if this.visible_document(&target)
                                    && this.popup.is_none()
                                    && !this.composing()
                                {
                                    this.context_menu(
                                        e.position,
                                        Popup::Header {
                                            id: target.clone(),
                                            split: this.comparing(),
                                        },
                                        w,
                                        cx,
                                    );
                                }
                            }),
                        )
                        .child(if path.is_empty() {
                            name.clone()
                        } else {
                            short_path(path)
                        })
                        .tooltip(move |_, cx| cx.new(|_| ui::Tooltip(name.clone().into())).into()),
                )
                .when(!path.is_empty(), |d| {
                    d.child(
                        self.bind(
                            Control::icon(
                                format!("copy-path-{id}"),
                                if copied_path {
                                    strings::COPIED
                                } else {
                                    "Copy path"
                                },
                                ActionIcon::Copy(copied_path),
                                None,
                            )
                            .size(ui::KeySize::Small),
                            Intent::CopyPath(id.to_owned(), path.to_owned()),
                            cx,
                        ),
                    )
                })
                .child(div().flex_1())
                .child(
                    self.bind(
                        Control::icon(
                            format!("find-{id}"),
                            "Find in document",
                            ActionIcon::Find,
                            None,
                        )
                        .size(ui::KeySize::Toolbar),
                        Intent::Find(id.to_owned()),
                        cx,
                    ),
                )
                .when(copied, |d| {
                    d.child(
                        div()
                            .id("document-copied")
                            .role(Role::Status)
                            .aria_label(strings::COPIED)
                            .text_color(rgb(GREEN))
                            .child(strings::COPIED),
                    )
                });
        }
        let mut body = column()
            .flex_1()
            .overflow_hidden()
            .id(format!("document-{id}"))
            .role(Role::Document)
            .aria_label(title.full)
            .child(bar);
        let patch = doc.format == "diff";

        if patch && !source.files.is_empty() {
            body = body.child(diff::overview(reader, compact));
        }
        if held
            && self
                .reader
                .workspace
                .borrow()
                .comparison(&self.view)
                .is_none()
        {
            body = body.child(
                small()
                    .px_4()
                    .pb_2()
                    .child("Kept for comparison. Open another document in a wide window."),
            );
        }

        let id = id.to_owned();
        let scroll = reader.scroll.clone();
        let footer = if patch && self.can_toggle_patch(&id) {
            Some(self.patch_footer(&id, compact, cx))
        } else {
            self.review_footer(&id, compact, cx)
        };
        let markdown = doc.format == "markdown";
        let observer = (markdown && self.view.selected_tab() == Some(&id))
            .then(|| viewport::observe(id.clone(), cx));
        let last = source.lines.len() - 1;
        let render = cx.processor(move |this, i, _, cx| {
            let item = this.source_row(&id, i, compact, cx);
            if markdown && (i == 0 || i == last) {
                column()
                    .w_full()
                    .when(i == 0, |d| d.pt(units(6.)))
                    .when(i == last, |d| d.pb(units(60.)))
                    .child(item)
                    .into_any_element()
            } else {
                item
            }
        });
        let contents = list(scroll, render).flex_1().min_h_0().w_full();
        div()
            .flex()
            .flex_1()
            .when(patch, |d| d.flex_grow(PATCH_GROW))
            .min_w_0()
            .child(
                body.child(contents.when(patch && !compact, |d| d.px(units(30.))))
                    .children(observer)
                    .children(footer),
            )
    }

    fn source_row(
        &self,
        id: &str,
        i: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let reader = &self.reader.workspace.borrow().readers[id];
        let selected = self.view.selected_tab() == Some(id);
        let i = if selected { reader.source_line(i) } else { i };
        let source = &reader.source;
        let doc = &source.doc;
        let markdown = doc.format == "markdown";
        let patch = doc.format == "diff";
        let raw = reader.raw || doc.line > 0 || source.files.is_empty();
        let measure = || {
            self.reader
                .workspace
                .borrow()
                .measurement
                .line(id, &reader.scroll, i)
        };
        if markdown && let Some(el) = self.review_line(id, i, compact, cx) {
            let disclosure = reader.structured() == Some(crate::artifacts::Kind::Audit)
                && !reader.review.list
                && reader
                    .item()
                    .is_some_and(|item| item.answer_line == Some(i));
            if selected
                && !disclosure
                && !(reader.review.list
                    && reader.structured().is_some()
                    && !source.artifact.screens.is_empty()
                    && source.artifact.list_lines.binary_search(&i).is_ok())
            {
                return column()
                    .w_full()
                    .child(el)
                    .child(measure())
                    .into_any_element();
            }
            return el;
        }
        let line = &source.lines[i];
        let span = &line.span;
        let full = &doc.text[span.clone()];
        let hits = overlapping(&reader.matches, span);
        let mut text = full;
        let mut row = div().w_full().min_h(units(CODE.1));
        if patch
            && !raw
            && let Some(file) = source.file(i)
        {
            let collapsed = reader.collapsed.contains(&file.start);
            if i == file.start {
                if collapsed || hits.is_empty() {
                    row = self.file_header(row, id, file, cx);
                    text = &file.path;
                }
            } else if collapsed || hits.is_empty() && line.style == Style::Metadata {
                return div().h_0().into_any_element();
            }
        }
        let n = (i + 1) as i32;
        let marked = doc.line > 0 && n >= doc.line && n <= doc.to.max(doc.line);
        let first = marked && n == doc.line;
        let last = marked && n == doc.to.max(doc.line);
        let margin = if compact { 12. } else { READING_MARGIN };
        let gutter = if compact { 32. } else { READING_MARGIN };

        let mut literal;
        let parsed = source.blocks.get(i);
        let block = if let Some(block) = parsed
            && (!marked || !block.empty())
            && hits.iter().all(|hit| block.shows(hit, &doc.text))
        {
            if block.empty() {
                return div().h_0().into_any_element();
            }
            block
        } else {
            literal = Block::literal(text, span.end - text.len());
            literal.level = parsed.map_or(0, |b| b.level);

            &literal
        };
        row = if markdown {
            PROSE
                .apply(row)
                .text_color(rgb(ON_KEY))
                .when(selected, |d| d.child(measure()))
        } else if patch {
            CODE.apply(mono(row))
        } else {
            SOURCE.apply(mono(row))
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
        } else if selected
            && matches!(
                reader.structured(),
                Some(
                    crate::artifacts::Kind::Plan
                        | crate::artifacts::Kind::Research
                        | crate::artifacts::Kind::Spec
                )
            )
            && !marked
        {
            row = row.px(units(margin));
            if reader.structured() == Some(crate::artifacts::Kind::Research)
                && let Some(s) = source
                    .artifact
                    .sections
                    .iter()
                    .find(|s| s.lines.contains(&i))
            {
                if s.summary() {
                    row = row.px(units(margin.min(14.)));
                } else {
                    row = row.pl(units(margin + 22.));
                }
            }
            if let Some(Screen::Decision(n)) = reader.screen() {
                if source.artifact.decisions[n].chosen == Some(i) {
                    row = row
                        .px(units(margin.min(14.)))
                        .rounded(units(RADIUS))
                        .py(units(12.))
                        .bg(rgb(SELECTION))
                        .text_color(rgb(BRIGHT));
                } else if full.starts_with("Rejected:") {
                    row = row.text_color(rgb(DIM));
                }
            }
        } else {
            let width = if compact { 24. } else { 30. };
            let number = if markdown { READER_NUMBER } else { SIDEBAR };
            row = row.pr(units(margin)).child(
                number
                    .apply(mono(div()))
                    .flex_none()
                    .min_w(units(width))
                    .text_right()
                    .mr(units(gutter - width))
                    .text_color(rgb(QUIET))
                    .when(marked, |d| {
                        d.bg(rgb(GOLD))
                            .text_color(rgb(ON_TAG))
                            .font_weight(FontWeight::BOLD)
                            .pr(units(4.))
                            .h_full()
                    })
                    .when(block.level == 1, |d| d.pt(units(6.)))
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

        let structured = selected.then(|| reader.structured()).flatten();
        let content = self.page_row(
            Page::Document(id.to_owned(), doc.hash.clone()),
            i,
            block,
            row,
            Marks {
                hits,
                active: reader.matches.get(reader.hit),
                selected: reader.selection(),
                pointed: marked,
                plan: structured == Some(crate::artifacts::Kind::Plan),
            },
            cx,
        );
        let Some(parsed) = parsed else { return content };
        if selected
            && reader.structured() == Some(crate::artifacts::Kind::Research)
            && let Some(n) = source
                .artifact
                .sections
                .iter()
                .position(|s| !s.summary() && s.lines.start == i)
        {
            let open = reader.review.expanded.contains(&n);
            let name = if open {
                "Collapse section"
            } else {
                "Expand section"
            };
            let toggle = Control::disclosure(format!("section-{n}"), name, name, open);
            return column()
                .w_full()
                .child(content)
                .child(div().px(units(margin)).child(self.document_control(
                    id,
                    toggle,
                    Op::At(n),
                    cx,
                )))
                .into_any_element();
        }
        if selected
            && !marked
            && let Some(kind) = reader.structured()
            && matches!(
                kind,
                crate::artifacts::Kind::Plan
                    | crate::artifacts::Kind::Spec
                    | crate::artifacts::Kind::Research
            )
        {
            if source.artifact.title_line == Some(i) {
                let badge = match kind {
                    crate::artifacts::Kind::Plan => format!(
                        "Plan, {} phases",
                        source
                            .artifact
                            .sections
                            .iter()
                            .filter(|s| s.phase.is_some())
                            .count()
                    ),
                    crate::artifacts::Kind::Spec => {
                        format!("Spec, {} decisions", source.decision_count)
                    }
                    _ => kind.label().into(),
                };
                return column()
                    .w_full()
                    .child(small().px(units(margin)).mb(units(7.)).child(badge))
                    .child(content)
                    .into_any_element();
            }
            if kind == crate::artifacts::Kind::Research
                && let Some(summary) = source
                    .artifact
                    .sections
                    .iter()
                    .find(|s| s.summary() && s.lines.contains(&i))
            {
                let first = i == summary.lines.start;
                let last = source.blocks[i + 1..summary.lines.end]
                    .iter()
                    .all(Block::empty);
                return column()
                    .w_full()
                    .px(units((margin - 14.).max(0.)))
                    .when(first, |d| d.pt(units(18.)))
                    .when(last, |d| d.pb(units(22.)))
                    .child(
                        column()
                            .w_full()
                            .bg(rgb(SHELL))
                            .pt(units(if first { 14. } else { parsed.gap }))
                            .pb(units(if last { 16. } else { 3. }))
                            .child(content),
                    )
                    .into_any_element();
            }
            if let Some(Screen::Decision(n)) = reader.screen()
                && source.artifact.decisions[n].chosen == Some(i)
            {
                return column()
                    .w_full()
                    .px(units((margin - 14.).max(0.)))
                    .pt(units(16.))
                    .child(content)
                    .into_any_element();
            }
        }
        let section = parsed.level == 2;
        let gap = if matches!(
            structured,
            Some(crate::artifacts::Kind::Plan | crate::artifacts::Kind::Spec)
        ) {
            if parsed.level >= 3 {
                SUBSECTION_BEFORE
            } else if parsed.gap > 0.
                && source.blocks[..i]
                    .iter()
                    .rev()
                    .find(|row| !row.empty())
                    .is_some_and(|row| row.level >= 3)
            {
                SUBSECTION_AFTER
            } else {
                parsed.gap
            }
        } else {
            parsed.gap
        };
        if gap == 0. {
            return content;
        }
        column()
            .w_full()
            .pt(units(gap))
            .when(section, |d| {
                d.child(
                    div()
                        .ml(units(gutter))
                        .mr(units(margin))
                        .h(units(1.))
                        .mb(units(24.))
                        .bg(rgb(BLUE).opacity(0.38)),
                )
            })
            .child(content)
            .into_any_element()
    }
    pub(crate) fn reveal_match(
        &self,
        id: &str,
        cell: &crate::markdown::Cell,
        layout: &crate::markdown::Layout,
    ) -> Option<gpui::AnyElement> {
        let reader = &self.reader.workspace.borrow().readers[id];
        let reveal = &reader.reveal_hit;
        if let Some(offset) = reveal.get()
            && let Some(range) = cell.project(&(offset..offset + 1))
        {
            let reveal = reveal.clone();
            let layout = layout.clone();
            return Some(
                gpui::canvas(
                    move |_, window, _| {
                        if reveal.take() == Some(offset)
                            && let Some(point) = layout.position_for_index(range.start)
                        {
                            window.request_autoscroll(gpui::Bounds::new(
                                point,
                                gpui::size(px(1.), pixels(window, READER_TITLE.1)),
                            ));
                        }
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .inset_0()
                .into_any_element(),
            );
        }
        None
    }

    pub(crate) fn selectable(
        &self,
        content: Div,
        id: &str,
        cell: &Rc<crate::markdown::Cell>,
        layout: &crate::markdown::Layout,
        cx: &Context<Self>,
    ) -> Div {
        let entity = cx.weak_entity();
        let id = id.to_owned();
        let parent = entity.clone();
        let target = id.clone();

        let layout = layout.clone();
        let cell = cell.clone();
        let event = move |p, begin: bool, window: &mut gpui::Window, cx: &mut gpui::App| {
            let index = layout.index_for_position(p).unwrap_or_else(|i| i);
            let Some(offset) = cell.source_offset(index, false) else {
                return;
            };
            let _ = parent.update(cx, |this, cx| {
                if this.composing()
                    || !this.visible_document(&target)
                    || !begin
                        && !(this.reader.workspace.borrow().dragging
                            && this.reader.workspace.borrow().reading() == Some(&target))
                {
                    return;
                }
                if begin {
                    this.dismiss(cx);
                    this.focus.focus(window, cx);
                    this.reader.workspace.borrow_mut().focus(target.clone());
                    this.reader.workspace.borrow_mut().dragging = true;
                }
                if let Some(reader) = this.reader.workspace.borrow_mut().readers.get_mut(&target) {
                    reader.drag_to(
                        cell.source_offset(index, true).unwrap_or(offset)..offset,
                        begin,
                    );
                }
                cx.notify();
            });
        };
        let down = event.clone();
        let right = entity.clone();
        let target = id.clone();
        content
            .cursor(gpui::CursorStyle::IBeam)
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
                    this.reader.workspace.borrow_mut().focus(target.clone());
                    this.edit_menu(e.position, cx)
                });
            })
    }
}

#[test]
fn short_path_keeps_the_last_folder_without_eliding_relative_files() {
    assert_eq!(short_path("/work/session/plans/é.md"), "…/plans/é.md");
    assert_eq!(short_path("notes/β.md"), "notes/β.md");
    assert_eq!(short_path("readme.md"), "readme.md");
}

#[test]
fn diff_gutters_use_old_lines_for_removals_and_restart_at_each_hunk() {
    let source=Source::new(Arc::new(Document{
        format:"diff".into(),
        text:"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -40,2 +41,2 @@ fn\n context\n--- removed\n+++ added\n@@ -2 +7 @@\n+more".into(),
        ..Default::default()
    }));
    assert_eq!(
        (source.files.len(), source.additions, source.deletions),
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

#[test]
fn reverse_drag_omits_the_same_hidden_delimiters_as_forward_drag() {
    let mut reader = Reader::new(Arc::new(Document {
        format: "markdown".into(),
        text: "a **ab** cd".into(),
        ..Default::default()
    }));
    let cell = &reader.source.blocks[0].cells[0];
    let edge = |i| cell.source_offset(i, true).unwrap()..cell.source_offset(i, false).unwrap();
    let (a, b) = (edge(2), edge(4));
    reader.drag_to(b.clone(), true);
    assert_eq!(reader.selected(), "");
    reader.drag_to(a.clone(), false);
    assert_eq!(reader.selected(), "ab");
    reader.drag_to(a, true);
    reader.drag_to(b, false);
    assert_eq!(reader.selected(), "ab");
}
