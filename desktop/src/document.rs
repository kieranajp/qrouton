mod diff;
use crate::markdown::{Block, Inks, Listing, Marks, Page, Sheet, Snippet, WELL_ABOVE, page_row};
pub(crate) use diff::Patch;
mod controls;
pub(crate) use controls::choice_name;
pub use controls::{answer_option, finding_row, task_row};
pub use screens::chapter;
mod diagrams;
mod footer;
mod found;
mod review;
mod screens;
mod viewport;
use crate::artifacts::{Artifact, Screen};
use crate::{
    answers::Answers,
    commands::{Copied, Intent},
    field::{DrawnField, Register},
    pane::{Controls, Draws, Event, Gesture, LinkTargets, MenuTarget, Sink, redraw, sink},
    session::{State, View},
    strings,
    terminal::Target,
    theme::*,
    ui::{
        self, ActionIcon, Button, Control, Tip as _,
        pulls::{PullState, Reference},
    },
};
use gpui::{
    Context, Div, EventEmitter, FontWeight, HighlightStyle, ListAlignment, ListOffset, ListState,
    MouseButton, Role, div, list, prelude::*, px, rgb,
};
use qrouton_rpc::v1::Document;
pub(crate) use review::{Op, Scope};
use std::{borrow::Cow, cell::Cell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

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

const PROBLEMS_HEIGHT: f32 = 132.;

impl Style {
    /// The colour of a changed line's plus or minus.
    fn sign(&self) -> Option<u32> {
        match self {
            Self::Added => Some(GREEN),
            Self::Removed => Some(RED),
            _ => None,
        }
    }
}

struct Line {
    span: Range<usize>,
    style: Style,
    numbers: Option<(Option<usize>, Option<usize>)>,
}
pub(crate) struct Source {
    pub doc: Arc<Document>,
    lines: Vec<Line>,
    pub artifact: Artifact,
    blocks: Vec<Block>,
    /// The lines of a file that may be coloured.
    file: Option<Listing>,
    decision_details: Vec<String>,
    decision_count: usize,
    /// The first paragraph of the summary.
    summary: Range<usize>,
    /// Whether its code has been coloured, or is waiting to be.
    coloured: Cell<bool>,
    files: Vec<diff::File>,
    /// The repositories in a patch of every one.
    covered: Option<String>,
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
        let name = path(&doc).rsplit('/').next().unwrap_or_default();
        let listed = !matches!(doc.format.as_str(), "markdown" | "diff")
            && !name.is_empty()
            && doc.text.lines().count() <= crate::syntax::MOST_FILE_LINES;
        let file = listed.then(|| {
            let row = |line: &Line| Block::literal(&doc.text[line.span.clone()], line.span.start);
            Listing::new(name, &doc.text, lines.iter().map(row).collect())
        });
        let mut decision_count = 0;
        let decision_details = artifact
            .decisions
            .iter()
            .map(|d| {
                if let Some(i) = d.chosen {
                    decision_count += 1;
                    return short_answer(&blocks[i..]);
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
        let summary = artifact
            .sections
            .iter()
            .find(|s| s.summary())
            .map_or(0..0, |s| paragraph(&blocks, s.lines.start + 1..s.lines.end));
        let files = diff::files(&doc.text, &lines);
        let covered = (doc.format == "diff")
            .then(|| diff::covered(&doc.text))
            .flatten();
        Self {
            covered,
            blocks,
            file,
            decision_details,
            decision_count,
            summary,
            coloured: Default::default(),
            doc,
            lines,
            artifact,
            files,
            additions,
            deletions,
        }
    }
}

/// The first sentence of the paragraph that these rows start with, as a list shows it.
fn short_answer(rows: &[Block]) -> String {
    let (mut text, mut code) = (String::new(), Vec::new());
    for row in rows.iter().take_while(|row| row.prose()) {
        let cell = &row.cells[0];
        if cell.text.starts_with(REJECTED) {
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        let start = text.len();
        code.extend(cell.code.iter().map(|r| r.start + start..r.end + start));
        text.push_str(&cell.text);
    }
    let end = text.match_indices(['.', '!', '?']).find_map(|(at, stop)| {
        let word = text[..at].rsplit(char::is_whitespace).next()?;
        // An option's letter ends in a stop too, as does “e.g.”.
        let short = word.chars().count() < 2 || matches!(word, "e.g" | "i.e" | "vs");
        let next = &text[at + stop.len()..];
        let ends = next.is_empty() || next.starts_with(char::is_whitespace);
        let goes_on = next.trim_start().starts_with(char::is_lowercase);
        let ends = ends && !short && !goes_on && !code.iter().any(|r| r.contains(&at));
        ends.then_some(at + usize::from(stop != "."))
    });
    let text = &text[..end.unwrap_or(text.len())];
    text.trim_start_matches(CHOSEN).trim().to_owned()
}

// Catches a decision cut short inside a file name, or one that fills the list.
#[test]
fn a_short_answer_is_the_first_sentence() {
    for (text, expected) in [
        ("Chosen: B, one driver. Others watch.", "B, one driver"),
        ("Chosen: B. One driver. Others watch.", "B. One driver"),
        (
            "Chosen: Edit main.go first. Then stop.",
            "Edit main.go first",
        ),
        ("Chosen: Edit main.go. Then stop.", "Edit main.go"),
        ("Chosen: Use `a. B` here. Then stop.", "Use a. B here"),
        ("Chosen: Keep it, e.g. Redis. Fine.", "Keep it, e.g. Redis"),
        ("Chosen: Why not? It works.", "Why not?"),
        (
            "Chosen: One driver\nfor each. Others watch.",
            "One driver for each",
        ),
        ("Chosen: Repeat\nRejected: Never. Ever.", "Repeat"),
    ] {
        assert_eq!(short_answer(&crate::markdown::parse(text, false)), expected);
    }
}

/// A row of a decision with its label drawn apart from the words after it. Nothing if that
/// would leave out a match.
fn decision_row(reader: &Reader, i: usize) -> Option<(Option<ui::Found>, Block)> {
    let source = &reader.source;
    let span = &source.lines[i].span;
    let text = &source.doc.text;
    let hits = reader.hits(i);
    let shows = |hits: &[Range<usize>], block: &Block| hits.iter().all(|h| block.shows(h, text));
    if let Some(value) = text[span.clone()].strip_prefix(CHOSEN) {
        let start = span.end - value.trim_start().len();
        let (label, rest) = hits.split_at(hits.partition_point(|hit| hit.start < start));
        let label = reader.colour(label, &["Chosen"])?.swap_remove(0);
        let block = source.blocks[i].prose_from(start);
        return shows(rest, &block).then_some((Some(label), block));
    }
    let style = HighlightStyle {
        color: Some(rgb(ON_KEY).into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let word = REJECTED.trim_end_matches(':');
    let block = source.blocks[i].lead(span.start, word, style)?;
    shows(hits, &block).then_some((None, block))
}

const CHOSEN: &str = "Chosen:";
const REJECTED: &str = "Rejected:";

/// The first paragraph among these lines.
fn paragraph(blocks: &[Block], mut lines: Range<usize>) -> Range<usize> {
    let Some(start) = lines.find(|&i| blocks[i].prose()) else {
        return 0..0;
    };
    let end = lines.find(|&i| !blocks[i].prose()).unwrap_or(lines.end);
    start..end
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
    pattern: Option<regex::Regex>,
    matches: Rc<Vec<Range<usize>>>,
    reveal_hit: Rc<Cell<Option<usize>>>,
    hit: usize,
    raw: bool,
    collapsed: std::collections::HashSet<usize>,
    /// Kept beside the selected document, where every line shows in the file's order.
    beside: bool,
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
        } else if let Some(item) = self.open_finding()
            && item.lines.contains(&slot)
        {
            item.order[slot - item.lines.start]
        } else {
            slot
        }
    }
    /// The row that draws a line, while one finding is open.
    fn slot(&self, line: usize) -> usize {
        self.open_finding()
            .and_then(|item| {
                let at = item.order.iter().position(|&l| l == line)?;
                Some(item.lines.start + at)
            })
            .unwrap_or(line)
    }
    /// The finding whose fields show in reading order.
    fn open_finding(&self) -> Option<&crate::artifacts::Item> {
        (!self.beside
            && !self.review.list
            && self.structured() == Some(crate::artifacts::Kind::Audit))
        .then(|| self.item())
        .flatten()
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
            pattern: None,
            matches: Default::default(),
            reveal_hit: Default::default(),
            hit: 0,
            raw: false,
            collapsed: Default::default(),
            beside: false,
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
        let beside = self.beside;
        if doc.source != old.source || doc.kind != old.kind {
            *self = Self::new(doc);
            self.beside = beside;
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
        self.beside = beside;
        if let (Some(new), Some(old)) = (&self.source.file, &old_source.file) {
            new.resume(old);
        }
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
        self.open_found_section();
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
            let at = (line - 1) as usize;
            let a = &self.source.artifact;
            if a.kind == Some(crate::artifacts::Kind::Research) {
                let pointed = a.sections.iter().position(|s| s.lines.contains(&at));
                self.review.expanded.extend(pointed);
            }
            self.review
                .reveal(&self.source.artifact, (line - 1) as usize);
            self.reveal((line - 1) as usize)
        }
    }
    fn reveal(&self, line: usize) {
        self.scroll.scroll_to(ListOffset {
            item_ix: self.slot(line).min(self.source.lines.len() - 1),
            offset_in_item: px(0.),
        });
    }
    /// Whether a line has a match or the agent's mark on it, which shows a hidden delimiter.
    fn exposed(&self, line: usize) -> bool {
        self.pointed(line) || !overlapping(&self.matches, &self.source.lines[line].span).is_empty()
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
        self.pattern = (!query.is_empty())
            .then(|| {
                regex::RegexBuilder::new(&regex::escape(query))
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .flatten();
        if let Some(pattern) = &self.pattern {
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
            self.open_found_section();
            let start = self.matches[self.hit].start;
            let line = self.source.lines.partition_point(|l| l.span.end <= start);
            self.show_file(line);
            self.review.reveal(&self.source.artifact, line);
            self.scroll.remeasure();
            let viewport = self.scroll.viewport_bounds();
            if self
                .scroll
                .bounds_for_item(self.slot(line))
                .is_none_or(|b| b.top() >= viewport.bottom() || b.bottom() <= viewport.top())
            {
                self.reveal(line);
            }
            self.reveal_hit.set(Some(start));
        } else {
            self.open_found_section();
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
    pub fn selected(&self) -> Cow<'_, str> {
        let text = &self.source.doc.text;
        let Some((first, last)) = self.selected_rows() else {
            return text[self.selection()].into();
        };
        let rows: Vec<_> = (first.0..=last.0)
            .map(|slot| &text[self.selection_on(self.source_line(slot))])
            .collect();
        rows.join("\n").into()
    }
    /// The first and last row of a selection inside the open finding, each with its offset.
    /// Its rows are not in the file's order, so no one range of the file holds it.
    fn selected_rows(&self) -> Option<((usize, usize), (usize, usize))> {
        let item = self.open_finding()?;
        let line = |edge: &Range<usize>| {
            let lines = &self.source.lines;
            lines.partition_point(|l| l.span.end < edge.end)
        };
        let (a, b) = (line(&self.anchor), line(&self.end));
        let all = self.selection().len() == self.source.doc.text.len();
        if all || !item.lines.contains(&a) || !item.lines.contains(&b) {
            return None;
        }
        let (a, b) = (self.slot(a), self.slot(b));
        Some(if (a, self.anchor.end) <= (b, self.end.end) {
            ((a, self.anchor.end), (b, self.end.start))
        } else {
            ((b, self.end.end), (a, self.anchor.start))
        })
    }
    /// The part of the selection that is on a line.
    fn selection_on(&self, line: usize) -> Range<usize> {
        let Some((first, last)) = self.selected_rows() else {
            return self.selection();
        };
        let slot = self.slot(line);
        if !(first.0..=last.0).contains(&slot) {
            return 0..0;
        }
        let span = &self.source.lines[line].span;
        let start = if slot == first.0 { first.1 } else { span.start };
        let end = if slot == last.0 { last.1 } else { span.end };
        start..end.max(start)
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

/// The editor that is open in a document.
#[derive(Clone, PartialEq)]
pub(crate) struct Editing {
    pub document: String,
    /// The key of the item whose note it edits. Find has none.
    pub note: Option<String>,
    pub field: DrawnField,
    pub blocked: bool,
}

/// Answers are equal only when they are the same copy, since every write makes a new one.
#[derive(Clone)]
pub(crate) struct Edits(pub Arc<Answers>);

impl PartialEq for Edits {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct Inputs {
    pub controls: Controls,
    pub width: f32,
    pub selected: Option<String>,
    /// The document kept for comparison, which shows only while `comparing`.
    pub companion: Option<String>,
    pub comparing: bool,
    pub copied: Option<Copied>,
    pub editing: Option<Editing>,
    /// Drafts for the selected document.
    pub edits: Option<Edits>,
    pub target: Result<Target, &'static str>,
}

#[derive(PartialEq)]
struct Name {
    icon: ui::TabIcon,
    full: String,
    label: String,
}

/// The part of the snapshot the reader draws besides its documents.
#[derive(Default, PartialEq)]
struct Shown {
    connected: bool,
    slug: String,
    instance: String,
    names: HashMap<String, Name>,
    errors: HashMap<String, String>,
    /// The current request for each document's diagrams, and whether it failed.
    diagrams: HashMap<String, (u32, bool)>,
    links: Arc<LinkTargets>,
    /// The state of each pull request GitHub has given, by its repository and number.
    pulls: HashMap<(String, i32), PullState>,
}

impl Shown {
    fn new(view: &View, companion: Option<&str>, links: &Arc<LinkTargets>) -> Self {
        let ids = || view.selected_tab().into_iter().chain(companion);
        let name = |id: &str| {
            let tab = view.surfaces.tabs.iter().find(|t| t.id == id)?;
            let name = crate::tabs::tab_name(view, tab);
            let label = tab.label.clone();
            Some((
                id.to_owned(),
                Name {
                    icon: name.icon,
                    full: name.full,
                    label,
                },
            ))
        };
        let error = |id: &str| Some((id.to_owned(), view.document_errors.get(id)?.clone()));
        Self {
            connected: matches!(view.status, State::Connected),
            slug: view.chrome.slug.clone(),
            instance: view.instance.clone(),
            names: ids().filter_map(name).collect(),
            errors: ids().filter_map(error).collect(),
            diagrams: view
                .diagrams
                .iter()
                .map(|(id, d)| (id.clone(), (d.request, d.failed)))
                .collect(),
            links: links.clone(),
            pulls: view
                .chrome
                .pull_requests
                .iter()
                .flat_map(|list| &list.items)
                .filter_map(|pr| {
                    let name = (pr.repo.to_lowercase(), pr.number);
                    Some((name, PullState::known(pr)?))
                })
                .collect(),
        }
    }
}

pub(crate) struct DocumentPane {
    /// Use `change` for anything the reader draws.
    pub workspace: Workspace,
    inputs: Inputs,
    shown: Shown,
    register: Register,
    draws: Draws,
}

impl EventEmitter<Event> for DocumentPane {}

impl DocumentPane {
    pub fn new(draws: Draws, register: Register, cx: &mut Context<Self>) -> Self {
        Self {
            workspace: Workspace::default(),
            inputs: Inputs {
                controls: Controls {
                    sink: sink(cx),
                    ..Default::default()
                },
                width: 0.,
                selected: None,
                companion: None,
                comparing: false,
                copied: None,
                editing: None,
                edits: None,
                target: Err(""),
            },
            shown: Shown::default(),
            register,
            draws,
        }
    }
    pub fn sink(&self) -> Sink {
        self.inputs.controls.sink.clone()
    }
    /// `drawing` says the window is mid-draw, when GPUI ignores a notify.
    pub fn accept(&mut self, next: Inputs, drawing: bool, cx: &mut Context<Self>) {
        if self.inputs == next {
            return;
        }
        let previous = std::mem::replace(&mut self.inputs, next);
        let resized = Inputs {
            width: self.inputs.width,
            ..previous
        };
        redraw(drawing, self.inputs == resized, cx);
    }
    /// Takes a new snapshot. `companion` is the document kept for comparison.
    pub fn sync(
        &mut self,
        view: &View,
        companion: Option<&str>,
        links: &Arc<LinkTargets>,
        cx: &mut Context<Self>,
    ) {
        let shown = Shown::new(view, companion, links);
        let changed = self.workspace.sync(view, companion);
        self.colour(cx);
        if changed || self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }
    /// Colours the code in documents that are new or have changed. Code that has
    /// not been read before shows in one colour until it has.
    fn colour(&mut self, cx: &mut Context<Self>) {
        let unread = self.workspace.colour();
        if unread.is_empty() {
            return;
        }
        let read = cx.background_spawn(async move {
            unread
                .into_iter()
                .map(|snippet| {
                    let lines = crate::syntax::read(&snippet.0, &snippet.1);
                    (snippet, lines.unwrap_or_default())
                })
                .collect()
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |pane, cx| {
                if pane.workspace.inks.learn(read) {
                    pane.workspace.paint();
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.workspace = Workspace::default();
        cx.notify();
    }
    /// Changes something the reader draws.
    pub fn change<T>(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut Workspace) -> T,
    ) -> T {
        cx.notify();
        action(&mut self.workspace)
    }

    fn selected(&self, id: &str) -> bool {
        self.inputs.selected.as_deref() == Some(id)
    }
    fn comparison(&self) -> Option<&str> {
        self.inputs
            .companion
            .as_deref()
            .filter(|_| self.inputs.comparing)
    }
    fn shows(&self, id: &str) -> bool {
        self.selected(id) || self.comparison() == Some(id)
    }
    fn editing(&self, id: &str) -> Option<&Editing> {
        self.inputs.editing.as_ref().filter(|e| e.document == id)
    }
    fn editing_note(&self, id: &str, key: &str) -> Option<&Editing> {
        self.editing(id).filter(|e| e.note.as_deref() == Some(key))
    }
    fn scope(&self) -> Scope<'_> {
        Scope {
            selected: self.inputs.selected.as_deref(),
            connected: self.shown.connected,
            instance: &self.shown.instance,
            edits: self.inputs.edits.as_ref().map(|edits| &*edits.0),
            target: self.inputs.target.as_ref().map_err(|reason| *reason),
        }
    }
    fn bind(&self, control: Control, intent: Intent) -> ui::Action {
        let enabled = self.workspace.enabled(&self.scope(), &intent);
        self.inputs.controls.bind(control, intent, enabled)
    }
    fn page_row(
        &self,
        id: &str,
        i: usize,
        block: &Block,
        line: Div,
        marks: Marks,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let doc = &self.workspace.readers[id].source.doc;
        let sheet = Sheet {
            controls: &self.inputs.controls,
            links: &self.shown.links,
            source: &doc.source,
            copied: self.inputs.copied.as_ref(),
            interactive: true,
            connected: self.shown.connected,
        };
        let page = Page::Document(id.to_owned(), doc.hash.clone());
        page_row(&sheet, page, i, block, line, marks, &|el, cell, layout| {
            (
                self.selectable(el, id, cell, layout, cx),
                self.reveal_match(id, cell, layout),
            )
        })
    }
}

impl Render for DocumentPane {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut docs = div().flex().size_full().min_h_0().min_w_0();
        self.workspace.measurement.begin();
        let comparison = self.comparison();
        if let Some(id) = comparison {
            docs = docs
                .child(self.document(id, true, cx))
                .child(div().w(units(1.)).bg(rgb(LINE)));
        }
        if let Some(selected) = self.inputs.selected.as_deref() {
            docs = docs.child(self.document(
                selected,
                comparison.is_some() || self.inputs.width < 500.,
                cx,
            ));
        }
        docs
    }
}

#[derive(Default)]
pub(crate) struct Workspace {
    measurement: viewport::Measurement,
    readers: HashMap<String, Reader>,
    /// The document whose text the pointer is selecting.
    dragging: Option<String>,
    inks: Inks,
    /// A document has closed since `inks` was last sorted.
    closed: bool,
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
            .and_then(Reader::on_screen)
            .is_some_and(|item| item.key == key)
    }
    #[cfg(test)]
    pub(crate) fn reader_count(&self) -> usize {
        self.readers.len()
    }

    /// Returns whether a document on screen changed or a viewport report needs another paint.
    fn sync(&mut self, view: &View, companion: Option<&str>) -> bool {
        self.measurement.select(view);
        let mut changed = self.measurement.owed;
        let shown = |id: &str| view.selected_tab() == Some(id) || companion == Some(id);
        #[cfg(test)]
        crate::session::burst::count(|c| c.reconciliations += 1);
        self.readers.retain(|id, reader| {
            reader.beside = view.selected_tab() != Some(id);
            let keep = view.document_tab(id) && view.documents.contains_key(id);
            changed |= !keep && shown(id);
            self.closed |= !keep;
            keep
        });
        for (id, doc) in &view.documents {
            if let Some(reader) = self.readers.get_mut(id) {
                changed |= shown(id) && !Arc::ptr_eq(&reader.source.doc, doc);
                reader.refresh(doc.clone());
            } else if view.document_tab(id) && shown(id) {
                changed = true;
                let mut reader = Reader::new(doc.clone());
                reader.beside = view.selected_tab() != Some(id);
                self.readers.insert(id.clone(), reader);
            }
        }
        changed
    }
    /// Returns the code that has to be read before it can be coloured.
    fn colour(&mut self) -> Vec<Snippet> {
        let changed = self
            .readers
            .values()
            .filter(|r| !r.source.coloured.replace(true))
            .count();
        if changed == 0 && !std::mem::take(&mut self.closed) {
            return Vec::new();
        }
        let pages = self
            .readers
            .values()
            .map(|r| (&*r.source.blocks, r.source.file.as_ref()));
        let unread = self.inks.want(pages);
        self.paint();
        unread
    }
    fn paint(&self) {
        for reader in self.readers.values() {
            self.inks
                .paint(&reader.source.blocks, reader.source.file.as_ref());
        }
    }
    pub fn begin_drag(&mut self, id: &str, edge: Range<usize>) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.drag_to(edge, true);
            self.dragging = Some(id.to_owned());
        }
    }
    pub fn end_drag(&mut self) {
        self.dragging = None;
    }
    pub fn find(&mut self, id: &str, query: &str, step: isize) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.find(query, step);
        }
    }
    pub fn end_find(&mut self, id: &str) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.end_find();
        }
    }
    pub fn selection(&self, id: &str) -> Option<Cow<'_, str>> {
        let text = self.readers.get(id)?.selected();
        (!text.is_empty()).then_some(text)
    }
    pub fn select_all(&mut self, id: &str) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.select_all();
        }
    }
    pub fn page(&mut self, id: &str, dir: f32) {
        if let Some(reader) = self.readers.get_mut(id) {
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

pub(crate) fn short_path(path: &str) -> String {
    let mut parts = path.rsplitn(3, '/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(file), Some(folder), Some(_)) if !folder.is_empty() => format!("…/{folder}/{file}"),
        _ => path.to_owned(),
    }
}

const SECTION_AFTER: f32 = 18.;
const PATCH_GROW: f32 = 1.3;

impl DocumentPane {
    fn document(&self, id: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        self.draws.count(|counts| counts.reader += 1);
        let open = self.workspace.readers.get(id).zip(self.shown.names.get(id));
        let Some((reader, title)) = open else {
            return div()
                .flex_1()
                .min_w_0()
                .p_4()
                .child(self.shown.errors.get(id).map_or_else(
                    || "Loading document…".into(),
                    |error| strings::document_error(error),
                ));
        };
        let source = reader.source.clone();
        let doc = &source.doc;
        if !reader.supported() {
            return div().flex_1().min_w_0().p_4().child(strings::UNSUPPORTED);
        }
        let path = path(doc);
        let name = if path.is_empty() && title.label.is_empty() {
            "Untitled".to_string()
        } else if path.is_empty() {
            title.label.clone()
        } else {
            path.to_owned()
        };
        let held = self.inputs.companion.as_deref() == Some(id);
        let mut bar = row()
            .id(format!("toolbar-{}\0{}", doc.source, doc.path))
            .flex_none()
            .gap(units(if compact { KEY_GAP } else { MAIN_GAP }))
            .h(units(READER_HEADER))
            .pt(units(6.))
            .px(units(if compact { 12. } else { READING_MARGIN }));
        if let Some(find) = self.editing(id).filter(|e| e.note.is_none()) {
            bar = bar.child(ui::find_bar(
                self.field(find, "Find", Some(reader.position())),
                |control, action| {
                    let intent = match action {
                        ui::FindAction::Previous => Intent::Search(id.into(), -1),
                        ui::FindAction::Next => Intent::Search(id.into(), 1),
                        ui::FindAction::Close => Intent::EndFind(id.into()),
                    };
                    self.bind(control, intent)
                },
            ));
        } else {
            // Anything the reader doesn't know draws as plain text, such as a config file.
            let file = !path.is_empty() && !matches!(doc.format.as_str(), "markdown" | "diff");
            bar = bar.child(if file {
                CODE.apply(mono(div()))
                    .flex_none()
                    .text_color(rgb(TEXT))
                    .child("File")
            } else {
                title.icon.render(false)
            });
            let copied_path =
                matches!(&self.inputs.copied,Some(Copied::Path(target)) if target==id);
            let copied = matches!(&self.inputs.copied,Some(Copied::Document(target)) if target==id);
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
                                // Keeps focus in place until the menu has recorded where to return it.
                                w.prevent_default();
                                cx.emit(Event::Menu {
                                    stamp: this.inputs.controls.stamp.clone(),
                                    at: e.position,
                                    on: MenuTarget::Header(target.clone()),
                                });
                            }),
                        )
                        .child(if path.is_empty() {
                            name.clone()
                        } else {
                            short_path(path)
                        })
                        .tip(name),
                )
                .when(!path.is_empty(), |d| {
                    d.child(self.bind(
                        Control::icon(
                            format!("copy-path-{id}"),
                            if copied_path {
                                strings::COPIED
                            } else {
                                "Copy path"
                            },
                            ActionIcon::Copy(copied_path),
                            None,
                        ),
                        Intent::CopyPath(id.to_owned(), path.to_owned()),
                    ))
                })
                .child(div().flex_1())
                .child(self.bind(
                    Control::icon(
                        format!("find-{id}"),
                        "Find in document",
                        ActionIcon::Find,
                        None,
                    ),
                    Intent::Find(id.to_owned()),
                ))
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
            .aria_label(title.full.clone())
            .child(bar);
        if !doc.problems.is_empty() {
            let lines = doc.problems.iter().enumerate().map(|(n, problem)| {
                secondary()
                    .debug_selector(|| format!("audit-problem-{n}"))
                    .flex_none()
                    .text_color(rgb(BRIGHT))
                    .child(problem.clone())
            });
            body = body.child(
                div()
                    .flex_none()
                    .px(units(if compact { 12. } else { READING_MARGIN }))
                    .pb(units(8.))
                    .child(
                        ui::notice("audit-problems")
                            .debug_selector(|| "audit-problems".into())
                            .aria_label(format!(
                                "{} {}",
                                strings::AUDIT_PROBLEMS,
                                doc.problems.join(" ")
                            ))
                            .max_h(units(PROBLEMS_HEIGHT))
                            .overflow_y_scroll()
                            .p(units(14.))
                            .gap(units(6.))
                            .child(
                                secondary()
                                    .font_weight(FontWeight::BOLD)
                                    .child(strings::AUDIT_PROBLEMS)
                                    .flex_none()
                                    .text_color(rgb(GOLD)),
                            )
                            .children(lines),
                    ),
            );
        }
        body = body.children(self.finding_index(id, compact));
        let patch = doc.format == "diff";

        if patch && !source.files.is_empty() {
            body = body.child(diff::overview(reader, &title.label, compact));
        }
        if held && !self.inputs.comparing {
            body = body.child(
                secondary()
                    .px_4()
                    .pb_2()
                    .child("Kept for comparison. Open another document in a wide window."),
            );
        }

        let id = id.to_owned();
        let scroll = reader.scroll.clone();
        let finding = self
            .inputs
            .editing
            .as_ref()
            .is_some_and(|e| e.note.is_none());
        let footer = if !finding && self.workspace.foldable(&id) {
            Some(self.patch_footer(&id, compact))
        } else {
            self.review_footer(&id, compact)
        };
        let markdown = doc.format == "markdown";
        let observer = (markdown && self.selected(&id)).then(|| viewport::observe(id.clone(), cx));
        let last = source.lines.len() - 1;
        let render = cx.processor(move |this, i, _, cx| {
            let mut item = this.source_row(&id, i, compact, cx);
            if let Some(lost) = this.lost_findings(&id, i) {
                let margin = if compact { 12. } else { READING_MARGIN };
                item = column()
                    .w_full()
                    .child(item)
                    .child(div().w_full().px(units(margin)).child(lost))
                    .into_any_element();
            }
            if this.ends_open_section(&id, i) {
                item = column()
                    .w_full()
                    .pb(units(SECTION_AFTER))
                    .child(item)
                    .into_any_element();
            }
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

    fn ends_open_section(&self, id: &str, i: usize) -> bool {
        let reader = &self.workspace.readers[id];
        self.selected(id)
            && reader.structured() == Some(crate::artifacts::Kind::Research)
            && reader
                .source
                .artifact
                .sections
                .iter()
                .enumerate()
                .any(|(n, s)| !s.summary() && s.lines.end == i + 1 && reader.review.opened(n))
    }

    fn source_row(
        &self,
        id: &str,
        i: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let reader = &self.workspace.readers[id];
        let selected = self.selected(id);
        let i = if selected { reader.source_line(i) } else { i };
        let source = &reader.source;
        let doc = &source.doc;
        let markdown = doc.format == "markdown";
        let patch = doc.format == "diff";
        let raw = reader.raw || doc.line > 0 || source.files.is_empty();
        let measure = || self.workspace.measurement.line(id, &reader.scroll, i);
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
        let mut row = div()
            .w_full()
            .min_h(units(if patch { DIFF.1 } else { CODE.1 }));
        let mut header = None;
        if patch
            && !raw
            && let Some(file) = source.file(i)
        {
            let collapsed = reader.collapsed.contains(&file.start);
            if i == file.start {
                if collapsed || hits.is_empty() {
                    header = Some(file);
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
        let opens =
            parsed.is_some_and(|b| b.fence) && source.blocks.get(i + 1).is_some_and(|b| b.top);
        let block = if let Some(block) = parsed
            && (!marked || !block.empty() && !block.fence)
            && hits.iter().all(|hit| block.shows(hit, &doc.text))
        {
            if block.empty() {
                return div().h_0().into_any_element();
            }
            block
        } else if let Some(file) = &source.file {
            &file.rows[i]
        } else {
            literal = Block::literal(text, span.end - text.len());
            if let Some(parsed) = parsed {
                literal.level = parsed.level;
                literal.well = parsed.well || parsed.fence;
                literal.top = parsed.top || opens;
                literal.bottom = parsed.bottom || parsed.fence && !opens;
            }
            if patch && let Some(colour) = line.style.sign() {
                literal.colour(0..1, colour);
            }
            &literal
        };
        let deciding = match reader
            .screen()
            .filter(|_| selected && !marked && reader.structured().is_some())
        {
            Some(Screen::Decision(n)) => Some(source.artifact.decisions[n].chosen == Some(i)),
            _ => None,
        };
        let relabelled = deciding
            .filter(|&chosen| chosen || full.starts_with(REJECTED))
            .and_then(|_| decision_row(reader, i));
        let block = relabelled.as_ref().map_or(block, |(_, block)| block);
        let shown = |i: usize| {
            parsed.is_some_and(|b| b.well)
                && source.blocks.get(i).is_some_and(|b| b.fence)
                && reader.exposed(i)
        };
        let joined = (
            block.top && i > 0 && shown(i - 1),
            block.bottom && shown(i + 1),
        );
        row = if markdown {
            PROSE
                .apply(row)
                .text_color(rgb(ON_KEY))
                .when(selected, |d| d.child(measure()))
        } else if patch {
            DIFF.apply(mono(row))
        } else {
            SOURCE.apply(mono(row))
        };
        if header.is_some() {
            row = row
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .text_color(rgb(BRIGHT));
        } else if patch {
            row = row.px(units(diff::patch_pad(compact)));
            if !raw {
                row = row.bg(rgb(WELL));
                if let Some((old, new)) = line.numbers {
                    let gutter = |num: Option<usize>| {
                        Metrics(LABEL.0, DIFF.1)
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
            if deciding == Some(true) {
                row = row.px_0().text_color(rgb(BRIGHT));
            } else if deciding.is_some() && full.starts_with(REJECTED) {
                row = row.text_color(rgb(DIM));
            }
        } else if selected
            && !marked
            && let Some(item) = reader.open_finding()
        {
            row = row.px(units(margin)).text_color(rgb(TEXT));
            match item.fields.iter().find(|f| f.lines.contains(&i)) {
                Some(field) if field.detail() => {
                    row = BODY.apply(row.pl(units(margin + controls::DETAIL_NAME)));
                }
                Some(field) if field.name == "Behaviour risk" => row = row.text_color(rgb(DIM)),
                _ => (),
            }
        } else {
            let width = if compact { 24. } else { 30. };
            let number = if block.well {
                Metrics(READER_NUMBER.0, CODE_BLOCK.1)
            } else if markdown {
                READER_NUMBER
            } else {
                SIDEBAR
            };
            row = row.pr(units(margin));
            if marked {
                // Behind the number, over the whole height of the row.
                row = row.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(units(width))
                        .bg(rgb(GOLD))
                        .when(first, |d| d.rounded_tl(units(2.)))
                        .when(last, |d| d.rounded_bl(units(2.))),
                );
            }
            row = row.child(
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
                    })
                    .when(block.level == 1, |d| d.pt(units(6.)))
                    .when(block.well && block.top && !joined.0, |d| {
                        d.pt(units(WELL_ABOVE))
                    })
                    .child(n.to_string()),
            );
        }
        let tint = |colour| rgb(if raw { PANEL } else { WELL }).blend(rgb(colour).opacity(0.10));
        row = match line.style {
            _ if header.is_some() => row,
            Style::File => row.bg(rgb(WELL)).py(units(8.)),
            Style::Added => row.bg(tint(GREEN)),
            Style::Removed => row.bg(tint(RED)),
            Style::Code if patch => row.text_color(rgb(DIM)),
            Style::Hunk => row.bg(rgb(WELL)).text_color(rgb(ACCENT_TEXT)).py(units(4.)),
            Style::Metadata => row.text_color(rgb(DIM)),
            _ => row,
        };
        // What stands in for a diagram touches the first line of its source.
        let under_status = source
            .artifact
            .diagrams
            .iter()
            .any(|d| d.start + 1 == i && !d.clone().any(|line| reader.exposed(line)));
        let above = match parsed {
            Some(parsed) if !joined.0 && !under_status => {
                let row = if opens { &source.blocks[i + 1] } else { parsed };
                row.gap
            }
            _ => 0.,
        };
        // The space between two pointed lines belongs to the block they make.
        let inside = marked && !first && parsed.is_some_and(|b| b.level != 2);
        if marked {
            row = row
                .bg(rgb(POINTED))
                .text_color(rgb(BRIGHT))
                .when(inside, |d| d.pt(units(above)))
                .when(first, |d| {
                    d.mt(units(16.)).pt(units(12.)).rounded_t(units(2.)).child(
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
                        .rounded_b(units(2.))
                        .border_b(units(STRONG_DEPTH))
                        .border_color(rgb(GOLD))
                        .mb(units(12.))
                });
        }

        let structured = selected.then(|| reader.structured()).flatten();
        let content = self.page_row(
            id,
            i,
            block,
            row,
            Marks {
                hits,
                active: reader.matches.get(reader.hit),
                selected: reader.selection_on(i),
                pointed: marked,
                plan: structured == Some(crate::artifacts::Kind::Plan),
                tight: false,
                file: source.file.is_some(),
                joined,
            },
            cx,
        );
        if let Some(file) = header {
            return self.file_header(content, id, file, compact);
        }
        // A list measures a row without its margins.
        let content = if marked {
            column().w_full().child(content).into_any_element()
        } else {
            content
        };
        let Some(parsed) = parsed else { return content };
        if selected
            && reader.structured() == Some(crate::artifacts::Kind::Research)
            && let Some(n) = source
                .artifact
                .sections
                .iter()
                .position(|s| !s.summary() && s.lines.start == i)
        {
            let open = reader.review.opened(n);
            let name = if open {
                "Collapse section"
            } else {
                "Expand section"
            };
            let toggle = Control::disclosure(format!("section-{n}"), name, name, open);
            return column()
                .w_full()
                .child(content)
                .child(
                    div()
                        .px(units(margin))
                        .child(self.document_control(id, toggle, Op::At(n))),
                )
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
                    .pt(units(5.))
                    .child(secondary().px(units(margin)).mb(units(7.)).child(badge))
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
                            .pt(units(if first { 14. } else { above }))
                            .pb(units(match (last, parsed.well && !parsed.bottom) {
                                (true, _) => 16.,
                                (_, true) => 0.,
                                _ => 3.,
                            }))
                            .child(content),
                    )
                    .into_any_element();
            }
            if deciding == Some(true) {
                let label = relabelled.and_then(|(label, _)| label);
                let block =
                    column()
                        .w_full()
                        .px(units(margin.min(14.)))
                        .py(units(12.))
                        .rounded(units(RADIUS))
                        .bg(rgb(SELECTION))
                        .children(label.map(|label| {
                            BODY.apply(div()).text_color(rgb(ACCENT_TEXT)).child(label)
                        }))
                        .child(content);
                return column()
                    .w_full()
                    .px(units((margin - 14.).max(0.)))
                    .pt(units(16.))
                    .child(block)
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
            } else if above > 0.
                && source.blocks[..i]
                    .iter()
                    .rev()
                    .find(|row| !row.empty())
                    .is_some_and(|row| row.level >= 3)
            {
                SUBSECTION_AFTER
            } else {
                above
            }
        } else {
            above
        };
        if gap == 0. || inside {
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
    fn reveal_match(
        &self,
        id: &str,
        cell: &crate::markdown::Cell,
        layout: &crate::markdown::Layout,
    ) -> Option<gpui::AnyElement> {
        let reader = &self.workspace.readers[id];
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

    fn selectable(
        &self,
        content: Div,
        id: &str,
        cell: &Rc<crate::markdown::Cell>,
        layout: &crate::markdown::Layout,
        cx: &Context<Self>,
    ) -> Div {
        let layout = layout.clone();
        let cell = cell.clone();
        let edge = Rc::new(move |p| {
            let index = layout.index_for_position(p).unwrap_or_else(|i| i);
            let offset = cell.source_offset(index, false)?;
            Some(cell.source_offset(index, true).unwrap_or(offset)..offset)
        });
        let pressed = edge.clone();
        let (press, drag, menu) = (id.to_owned(), id.to_owned(), id.to_owned());
        let select = |this: &Self, id: &str, gesture| Event::Select {
            stamp: this.inputs.controls.stamp.clone(),
            id: id.to_owned(),
            gesture,
        };
        content
            .cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    if let Some(edge) = pressed(e.position) {
                        window.prevent_default();
                        cx.emit(select(this, &press, Gesture::Drag(edge)));
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && this.workspace.dragging.as_ref() == Some(&drag)
                    && let Some(edge) = edge(e.position)
                    && let Some(reader) = this.workspace.readers.get_mut(&drag)
                {
                    reader.drag_to(edge, false);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.emit(select(this, &menu, Gesture::Menu(e.position)));
                }),
            )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Popup,
        session::{Mode, channels},
        terminal::{Size, Terminal},
        window::Workbench,
    };
    use gpui::{Entity, TestAppContext, VisualTestContext};

    /// Keep the returned worker, because a report it cannot take redraws the reader.
    fn open(cx: &mut TestAppContext) -> (Entity<Workbench>, impl Sized, &mut VisualTestContext) {
        let (commands, _, worker) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let mut provider = Terminal::new("provider".into(), "one".into(), Size::default());
        provider.output(&qrouton_rpc::v1::TerminalOutput {
            terminal_id: "provider".into(),
            lifetime: "one".into(),
            replay: true,
            data: b"$".to_vec(),
            ..Default::default()
        });
        let mut view = View {
            status: State::Connected,
            active: "provider".into(),
            panes: vec![provider.pane],
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.terminal = "provider".into();
        for id in ["plan", "notes"] {
            view.surfaces.tabs.push(qrouton_rpc::v1::Tab {
                id: id.into(),
                kind: "document".into(),
                ..Default::default()
            });
            let doc = Document {
                format: "markdown".into(),
                kind: Some("TODO".into()),
                text: "- [ ] First".into(),
                source: format!("{id}.md"),
                hash: "one".into(),
                ..Default::default()
            };
            view.documents.insert(id.into(), doc.into());
        }
        let (views, updates) = tokio::sync::watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.simulate_resize(gpui::size(px(1440.), px(900.)));
        cx.run_until_parked();
        drop(views);
        (root, worker, cx)
    }

    #[gpui::test]
    fn a_close_from_an_earlier_find_bar_leaves_a_reopened_one_alone(cx: &mut TestAppContext) {
        let (root, _worker, cx) = open(cx);
        for reopened in [true, false] {
            root.update(cx, |w, cx| w.open_find("plan", cx));
            cx.run_until_parked();
            cx.update(|_, cx| {
                let reader = root.read(cx).reader.clone();
                reader.update(cx, |pane, cx| {
                    let controls = &pane.inputs.controls;
                    cx.emit(Event::Press {
                        stamp: controls.stamp.clone(),
                        editor: controls.editor,
                        intent: Intent::EndFind("plan".into()),
                        keyboard: false,
                    })
                });
                if reopened {
                    root.update(cx, |w, cx| {
                        w.dismiss(cx);
                        w.open_find("plan", cx);
                    });
                }
            });
            assert_eq!(root.read_with(cx, |w, _| w.searching()), reopened);
        }
    }

    fn show_code(root: &Entity<Workbench>, text: &str, cx: &mut VisualTestContext) {
        root.update(cx, |w, cx| {
            let mut next = w.view.clone();
            let doc = Arc::make_mut(next.documents.get_mut("plan").unwrap());
            doc.hash = text.into();
            doc.text = text.into();
            doc.kind = None;
            w.receive(Arc::new(next), cx);
        });
    }

    fn show_file(root: &Entity<Workbench>, text: &str, cx: &mut VisualTestContext) {
        root.update(cx, |w, cx| {
            let mut next = w.view.clone();
            let doc = Arc::make_mut(next.documents.get_mut("plan").unwrap());
            (doc.format, doc.path) = (String::new(), "src/main.rs".into());
            (doc.hash, doc.text, doc.kind) = (text.into(), text.into(), None);
            w.receive(Arc::new(next), cx);
        });
    }

    // Colour comes back while someone is reading, so a jump would lose their place.
    #[gpui::test]
    fn colour_arriving_late_moves_no_line_and_keeps_the_selection_and_matches(
        cx: &mut TestAppContext,
    ) {
        for file in [false, true] {
            let (root, _worker, cx) = open(cx);
            let code = "// a comment that is long enough to wrap in a narrow pane, twice over if need be\nlet a = \"b\";\n"
            .repeat(30);
            let text = format!("one\n\n```rs\n{code}```\n\nlast");
            if file {
                show_file(&root, &code, cx);
            } else {
                show_code(&root, &text, cx);
            }
            root.update(cx, |w, cx| {
                w.reader.update(cx, |pane, cx| {
                    pane.change(cx, |ws| {
                        let reader = ws.readers.get_mut("plan").unwrap();
                        reader.find("enough", 1);
                        reader.at(10, true);
                        reader.at(90, false);
                        reader.scroll.scroll_to(ListOffset {
                            item_ix: 5,
                            offset_in_item: px(7.),
                        });
                    })
                })
            });
            let state = |cx: &mut VisualTestContext| {
                let rows: Vec<_> = (3..20)
                    .map(|i| {
                        cx.debug_bounds(Box::leak(format!("document-plan-{i}").into_boxed_str()))
                    })
                    .collect();
                root.read_with(cx, |w, cx| {
                    let reader = &w.reader.read(cx).workspace.readers["plan"];
                    let top = reader.scroll.logical_scroll_top();
                    let copied = reader.selected().into_owned();
                    let at = (top.item_ix, top.offset_in_item);
                    let kept = (reader.selection(), copied, reader.matches.clone(), at, rows);
                    let lines = reader.source.file.as_ref().map(|file| &file.rows);
                    (
                        lines.unwrap_or(&reader.source.blocks)[6].cells[0]
                            .tokens()
                            .len(),
                        kept,
                    )
                })
            };
            let (plain, before) = state(cx);
            assert_eq!(plain, 0);
            assert!(!before.1.is_empty() && !before.2.is_empty());
            assert!(before.4.iter().flatten().count() > 5);
            cx.run_until_parked();
            let (coloured, after) = state(cx);
            assert!(coloured > 0);
            assert_eq!(after, before);
        }
    }

    // The daemon sends the whole file each time, so an edit elsewhere must not drop the colours.
    #[gpui::test]
    fn an_edit_recolours_only_the_code_that_changed(cx: &mut TestAppContext) {
        let (root, _worker, cx) = open(cx);
        let text =
            |word: &str, b: &str| format!("{word}\n\n```go\nfunc a() {{}}\n```\n\n```go\n{b}\n```");
        let coloured = |cx: &mut VisualTestContext| {
            root.read_with(cx, |w, cx| {
                let blocks = &w.reader.read(cx).workspace.readers["plan"].source.blocks;
                [3, 7].map(|i| !blocks[i].cells[0].tokens().is_empty())
            })
        };
        show_code(&root, &text("one", "var b = 1"), cx);
        assert_eq!(coloured(cx), [false, false]);
        // This version is gone before its colours arrive.
        show_code(&root, &text("two", "var c = 2"), cx);
        cx.run_until_parked();
        assert_eq!(coloured(cx), [true, true]);
        show_code(&root, &text("three", "var d = 3"), cx);
        assert_eq!(coloured(cx), [true, false]);
        cx.run_until_parked();
        assert_eq!(coloured(cx), [true, true]);
        root.read_with(cx, |w, cx| {
            assert_eq!(w.reader.read(cx).workspace.inks.len(), 2)
        });
        // Closing the only document with code forgets its colours.
        root.update(cx, |w, cx| {
            let mut next = w.view.clone();
            next.documents.remove("plan");
            w.receive(Arc::new(next), cx);
            assert_eq!(w.reader.read(cx).workspace.inks.len(), 0);
        });
    }

    // Catches a file that goes to one colour at each save while an agent works on it, and colours
    // that outlive a change that leaves it plain.
    #[gpui::test]
    fn an_edited_file_keeps_the_colours_around_the_edit(cx: &mut TestAppContext) {
        let (root, _worker, cx) = open(cx);
        let coloured = |cx: &mut VisualTestContext| -> Vec<bool> {
            root.read_with(cx, |w, cx| {
                let file = &w.reader.read(cx).workspace.readers["plan"].source.file;
                let rows = file.as_ref().unwrap().rows.iter();
                rows.map(|row| !row.cells[0].tokens().is_empty()).collect()
            })
        };
        show_file(&root, "let a = 1;\nlet b = 2;\nlet c = 3;", cx);
        assert_eq!(coloured(cx), [false; 3]);
        cx.run_until_parked();
        assert_eq!(coloured(cx), [true; 3]);
        show_file(&root, "let a = 1;\nlet x = 4;\nlet y = 5;\nlet c = 3;", cx);
        assert_eq!(coloured(cx), [true, false, false, true]);
        cx.run_until_parked();
        assert_eq!(coloured(cx), [true; 4]);
        show_file(&root, &format!("let a = 1;\n{}", "b".repeat(1001)), cx);
        cx.run_until_parked();
        assert_eq!(coloured(cx), [false; 2]);
    }

    // The pointer can reach the field before the frame that shows the last keystroke.
    #[gpui::test]
    fn a_pointer_ahead_of_the_next_frame_keeps_the_caret_inside_the_live_text(
        cx: &mut TestAppContext,
    ) {
        let (root, _worker, cx) = open(cx);
        for drag in [false, true] {
            root.update(cx, |w, cx| w.open_find("plan", cx));
            cx.run_until_parked();
            cx.simulate_keystrokes("a b c d");
            let field = cx.debug_bounds("search").unwrap();
            let end = gpui::point(field.right() - px(20.), field.center().y);
            cx.update(|window, cx| {
                root.update(cx, |w, cx| {
                    let input = w.editor.field_mut().unwrap();
                    input.field.dragging = drag;
                    let outcome = input.edit_key("backspace", false, true).unwrap();
                    w.changed(outcome, cx);
                });
                let event = if drag {
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position: end,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Default::default(),
                    })
                } else {
                    gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                        position: end,
                        button: MouseButton::Left,
                        click_count: 1,
                        modifiers: Default::default(),
                        first_mouse: false,
                    })
                };
                window.dispatch_event(event, cx);
            });
            cx.simulate_keystrokes("backspace");
            assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "ab");
            root.update(cx, |w, cx| w.dismiss(cx));
        }
    }

    #[gpui::test]
    fn a_composition_blocks_the_header_menu_but_not_a_diagram_menu(cx: &mut TestAppContext) {
        let (root, _worker, cx) = open(cx);
        root.update(cx, |w, cx| {
            w.open_find("plan", cx);
            w.editor.field_mut().unwrap().replace(None, "x", true, None);
        });
        for (on, opens) in [
            (MenuTarget::Header("plan".into()), false),
            (
                MenuTarget::Image(Page::Document("plan".into(), "one".into()), 1),
                true,
            ),
        ] {
            root.update_in(cx, |w, window, cx| {
                let menu = Event::Menu {
                    stamp: crate::pane::Stamp::new(&w.view),
                    at: Default::default(),
                    on,
                };
                w.on_pane(&menu, window, cx);
                assert_eq!(w.popup.is_some(), opens);
            });
        }
    }

    // A bitmap of another size blurs when stretched and breaks up small text when shrunk.
    #[gpui::test]
    fn a_diagram_is_redrawn_at_each_size_it_is_shown(cx: &mut TestAppContext) {
        let (root, _worker, cx) = open(cx);
        root.update(cx, |w, cx| {
            let mut next = w.view.clone();
            let doc = Arc::make_mut(next.documents.get_mut("plan").unwrap());
            (doc.text, doc.hash) = ("```d2\na\n```".into(), "two".into());
            let mut diagrams = crate::diagrams::Diagrams::default();
            assert!(diagrams.accept(qrouton_rpc::v1::RenderedDiagram {
                line: 1,
                svg:
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="200"/>"#.into(),
                ..Default::default()
            }));
            next.diagrams.insert("plan".into(), diagrams);
            w.receive(Arc::new(next), cx);
        });
        let act = |op: Option<Op>, cx: &mut VisualTestContext| {
            root.update(cx, |w, cx| {
                w.reader.update(cx, |pane, cx| {
                    let reader = pane.workspace.readers.get_mut("plan").unwrap();
                    op.into_iter().for_each(|op| reader.diagram_action(op));
                    cx.notify();
                });
                cx.notify();
            });
            cx.run_until_parked();
            root.read_with(cx, |w, cx| {
                let frames = &w.reader.read(cx).workspace.readers["plan"].drawings.frames;
                let image = frames[&0].picture.as_ref().unwrap().image((0, 0)).unwrap();
                image.size(0).width.0 as f32
            })
        };
        let pane = act(None, cx);
        assert!(pane < 2000., "{pane}");
        let zoomed = act(Some(Op::Zoom(0, 1)), cx);
        assert!((zoomed / pane - 1.25).abs() < 0.01, "{pane} to {zoomed}");
        assert_eq!(act(Some(Op::Zoom(0, 0)), cx), pane);
        assert!(act(Some(Op::Full(0)), cx) > pane);
        assert_eq!(act(Some(Op::Full(0)), cx), pane);
    }

    #[gpui::test]
    fn each_part_of_a_snapshot_the_reader_shows_redraws_it(cx: &mut TestAppContext) {
        let changes: [(&str, fn(&mut View)); 7] = [
            ("nothing", |v| v.chrome.branch = "other".into()),
            ("error", |v| {
                v.document_errors.insert("plan".into(), "gone".into());
            }),
            ("name", |v| v.surfaces.tabs[0].label = "Renamed".into()),
            ("another name", |v| {
                v.surfaces.tabs[1].label = "Renamed".into()
            }),
            ("diagram request", |v| {
                v.diagrams.insert("plan".into(), Default::default());
            }),
            ("diagram failure", |v| {
                v.diagrams.get_mut("plan").unwrap().failed = true
            }),
            ("instance", |v| v.instance = "restarted".into()),
        ];
        let (root, _worker, cx) = open(cx);
        for (name, change) in changes {
            let start = root.read_with(cx, |w, _| w.draw_counts());
            root.update(cx, |w, cx| {
                let mut next = w.view.clone();
                change(&mut next);
                w.receive(Arc::new(next), cx);
            });
            cx.run_until_parked();
            let end = root.read_with(cx, |w, _| w.draw_counts());
            assert!(end.root > start.root, "{name}");
            let unseen = matches!(name, "nothing" | "another name");
            assert_eq!(end.reader > start.reader, !unseen, "{name}");
        }
    }

    #[gpui::test]
    fn each_value_the_window_pushes_redraws_the_reader(cx: &mut TestAppContext) {
        type Change = fn(&mut Workbench, &mut Context<Workbench>);
        let changes: [(&str, Change); 9] = [
            ("nothing", |_, _| ()),
            ("menu", |w, _| w.popup = Some(Popup::App)),
            ("no menu", |w, _| w.popup = None),
            ("copied", |w, cx| {
                w.copy_with_feedback("".into(), Copied::Path("plan".into()), cx)
            }),
            ("find", |w, cx| w.open_find("plan", cx)),
            ("caret", |w, _| {
                w.editor.field_mut().unwrap().replace(None, "x", true, None);
            }),
            ("blocked", |w, _| w.navigating = true),
            ("drafts", |w, _| {
                let key = w.answer_key(&w.view.documents["plan"]);
                Arc::make_mut(w.answers.get_mut(&key).unwrap()).sending = true;
            }),
            ("target", |w, _| w.view.chrome.terminal = "other".into()),
        ];
        let (root, _worker, cx) = open(cx);
        let draws = |cx: &mut VisualTestContext| root.read_with(cx, |w, _| w.draw_counts());
        for (name, change) in changes {
            let start = draws(cx);
            root.update(cx, |w, cx| {
                change(w, cx);
                cx.notify();
            });
            cx.run_until_parked();
            let end = draws(cx);
            assert!(end.root > start.root, "{name}");
            assert_eq!(end.reader > start.reader, name != "nothing", "{name}");
        }
    }
}
