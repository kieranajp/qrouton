pub(crate) mod layout;
mod render;
use crate::syntax::{self, Token};
pub(crate) use layout::Layout;
use std::rc::Rc;

use gpui::{FontStyle, FontWeight, HighlightStyle};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{collections::HashMap, ops::Range};

pub(crate) use render::{Marks, Page, Sheet, WELL_ABOVE, page_row};

/// Stands for the square before an item in a list without numbers.
const BULLET: &str = "▪";

#[derive(Default)]
pub(crate) struct Block {
    pub level: u8,
    pub gap: f32,
    depth: usize,
    marker: Option<String>,
    task: Option<bool>,
    quote: bool,
    table_head: bool,
    table: Option<Rc<layout::Table>>,
    /// Whether the row is code, and whether it is the first or last row of its block.
    pub well: bool,
    pub top: bool,
    pub bottom: bool,
    /// Whether the row is a code block's delimiter, which draws nothing.
    pub fence: bool,
    /// Whether the block opened on the row before this one.
    fenced: bool,
    pub copy: Option<String>,
    /// What the fence calls the language, on the same row as `copy`.
    language: String,
    pub cells: Vec<Rc<Cell>>,
}

#[derive(Default, Clone)]
pub(crate) struct Cell {
    pub text: String,
    map: Vec<Segment>,
    pub code: Vec<Range<usize>>,
    pub emphasis: Vec<(Range<usize>, HighlightStyle)>,
    pub links: Vec<(Range<usize>, String)>,
    hover: Rc<std::cell::Cell<bool>>,
    flow: std::cell::RefCell<Option<layout::Cache>>,
    tokens: std::cell::RefCell<Vec<(Range<usize>, Token)>>,
}

#[derive(Clone)]
struct Segment {
    source: Range<usize>,
    visible: Range<usize>,
}

impl Cell {
    fn suffix(&self, source: usize) -> Option<Self> {
        let start = self.project(&(source..usize::MAX))?.start;
        let rebase = |range: &mut Range<usize>| {
            range.start = range.start.saturating_sub(start);
            range.end = range.end.saturating_sub(start);
            range.start < range.end
        };
        let mut cell = self.clone();
        cell.flow = Default::default();
        cell.text.drain(..start);
        cell.map.retain_mut(|segment| {
            segment.source.start = segment.source.start.max(source);
            rebase(&mut segment.visible)
        });
        cell.code.retain_mut(rebase);
        cell.emphasis.retain_mut(|(range, _)| rebase(range));
        cell.links.retain_mut(|(range, _)| rebase(range));
        Some(cell)
    }

    #[cfg(test)]
    pub fn tokens(&self) -> Vec<(Range<usize>, Token)> {
        self.tokens.borrow().clone()
    }

    pub fn push(&mut self, text: &str, source: Range<usize>) -> Range<usize> {
        let start = self.text.len();
        self.text.push_str(text);
        let visible = start..self.text.len();
        if !visible.is_empty() {
            self.map.push(Segment {
                source,
                visible: visible.clone(),
            });
        }
        visible
    }

    pub fn source_offset(&self, index: usize, left: bool) -> Option<usize> {
        let i = self
            .map
            .partition_point(|s| s.visible.end < index || !left && s.visible.end == index);
        let s = self.map.get(i).or_else(|| self.map.last())?;
        if index >= s.visible.end {
            Some(s.source.end)
        } else if s.source.len() == s.visible.len() {
            Some(s.source.start + index.saturating_sub(s.visible.start))
        } else {
            Some(s.source.start)
        }
    }

    pub fn project(&self, source: &Range<usize>) -> Option<Range<usize>> {
        if source.is_empty() {
            return None;
        }
        let first = self.map.partition_point(|s| s.source.end <= source.start);
        let last = self.map.partition_point(|s| s.source.start < source.end);
        if first >= last {
            return None;
        }
        let a = &self.map[first];
        let b = &self.map[last - 1];
        let mut range = a.visible.start..b.visible.end;
        if a.source.len() == a.visible.len() {
            range.start += source.start.saturating_sub(a.source.start);
        }
        if b.source.len() == b.visible.len() {
            range.end -= b.source.end.saturating_sub(source.end);
        }
        Some(range)
    }
}

impl Block {
    pub fn prose_from(&self, source: usize) -> Self {
        Self {
            cells: self
                .cells
                .iter()
                .filter_map(|cell| cell.suffix(source).map(Rc::new))
                .collect(),
            ..Default::default()
        }
    }

    pub fn literal(text: &str, start: usize) -> Self {
        let mut cell = Cell::default();
        cell.push(text, start..start + text.len());
        Self {
            cells: vec![Rc::new(cell)],
            ..Default::default()
        }
    }

    /// Colours part of a row's first cell.
    pub fn colour(&mut self, range: Range<usize>, colour: u32) {
        let style = HighlightStyle {
            color: Some(gpui::rgb(colour).into()),
            ..Default::default()
        };
        if let Some(cell) = self.cells.first_mut() {
            Rc::make_mut(cell).emphasis.push((range, style));
        }
    }

    /// The row without the colon after its first word, which gets a style of its own.
    pub fn lead(&self, start: usize, word: &str, style: HighlightStyle) -> Option<Self> {
        let rest = self.cells.first()?.suffix(start + word.len() + 1)?;
        let mut cell = Cell::default();
        let lead = cell.push(word, start..start + word.len());
        let shift = |range: Range<usize>| range.start + lead.end..range.end + lead.end;
        cell.text.push_str(&rest.text);
        cell.map.extend(rest.map.into_iter().map(|s| Segment {
            source: s.source,
            visible: shift(s.visible),
        }));
        cell.code = rest.code.into_iter().map(shift).collect();
        cell.links = rest
            .links
            .into_iter()
            .map(|(r, url)| (shift(r), url))
            .collect();
        cell.emphasis = rest
            .emphasis
            .into_iter()
            .map(|(r, s)| (shift(r), s))
            .collect();
        cell.emphasis.insert(0, (lead, style));
        Some(Self {
            cells: vec![Rc::new(cell)],
            ..Default::default()
        })
    }

    pub fn strong_start(&self) -> Option<&str> {
        let c = self.cells.first()?;
        let (r, style) = c.emphasis.first()?;
        (r.start == 0 && style.font_weight.is_some()).then(|| &c.text[r.clone()])
    }
    pub fn file_parts(&self) -> Option<(Self, Self)> {
        let [path, description] = self.cells.as_slice() else {
            return None;
        };
        let mut path = (**path).clone();
        path.code.clear();
        let start = path.text.rfind('/').map_or(0, |i| i + 1);
        path.emphasis.push((
            start..path.text.len(),
            HighlightStyle {
                color: Some(gpui::rgb(crate::theme::BRIGHT).into()),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
        ));
        Some((
            Self {
                cells: vec![Rc::new(path)],
                ..Default::default()
            },
            Self {
                cells: vec![description.clone()],
                ..Default::default()
            },
        ))
    }
    /// Whether the row is part of a paragraph outside any list, table or quote.
    pub fn prose(&self) -> bool {
        !self.empty()
            && self.level == 0
            && self.depth == 0
            && !self.quote
            && !self.well
            && self.table.is_none()
    }
    pub fn empty(&self) -> bool {
        !self.well && self.marker.is_none() && self.cells.iter().all(|c| c.text.is_empty())
    }

    pub fn shows(&self, hit: &Range<usize>, text: &str) -> bool {
        self.cells.iter().any(|cell| {
            cell.project(hit)
                .is_some_and(|r| cell.text[r] == text[hit.clone()])
        })
    }

    fn cell(&mut self) -> &mut Cell {
        if self.cells.is_empty() {
            self.cells.push(Rc::default());
        }
        Rc::make_mut(self.cells.last_mut().unwrap())
    }
}

/// A code block's language, or a file's name, and its text.
pub(crate) type Snippet = (syntax::Code, String);

/// A file that isn't Markdown, with a row for each of its lines.
pub(crate) struct Listing {
    snippet: Snippet,
    pub rows: Vec<Block>,
}

impl Listing {
    pub fn new(name: &str, text: &str, rows: Vec<Block>) -> Self {
        Self {
            snippet: (syntax::Code::File(name.into()), text.into()),
            rows,
        }
    }

    /// Keeps the colours above and below an edit while the file is read again.
    pub fn resume(&self, old: &Self) {
        if self.snippet.0 != old.snippet.0 {
            return;
        }
        let keep = |(new, old): (&Block, &Block)| {
            let (Some(new), Some(old)) = (new.cells.first(), old.cells.first()) else {
                return false;
            };
            let same = new.text == old.text;
            if same {
                new.tokens.replace(old.tokens.borrow().clone());
            }
            same
        };
        let (new, old) = (self.rows.iter(), old.rows.iter());
        if !new.clone().zip(old.clone()).all(keep) {
            _ = new.rev().zip(old.rev()).all(keep);
        }
    }
}

/// The code in a page or a file, with its rows from the first line on.
fn snippets<'a>(
    page: &'a [Block],
    file: Option<&'a Listing>,
) -> impl Iterator<Item = (Snippet, &'a [Block])> {
    let blocks = page.iter().enumerate().filter_map(move |(i, block)| {
        let text = block.copy.as_ref().filter(|_| !block.language.is_empty())?;
        let code = syntax::Code::Block(block.language.clone());
        Some(((code, text.clone()), &page[i..]))
    });
    blocks.chain(file.map(|file| (file.snippet.clone(), &file.rows[..])))
}

/// The colours of the code that is on show. Nothing stands for code that is still being read.
#[derive(Default)]
pub(crate) struct Inks(HashMap<Snippet, Option<syntax::Lines>>);

impl Inks {
    /// Forgets code that is no longer in `pages`, and returns what has yet to be read.
    pub fn want<'a>(
        &mut self,
        pages: impl Iterator<Item = (&'a [Block], Option<&'a Listing>)>,
    ) -> Vec<Snippet> {
        let mut kept = HashMap::new();
        let mut unread = Vec::new();
        for (snippet, _) in pages.flat_map(|(page, file)| snippets(page, file)) {
            if kept.contains_key(&snippet) {
                continue;
            }
            let lines = self.0.remove(&snippet).unwrap_or_else(|| {
                unread.push(snippet.clone());
                None
            });
            kept.insert(snippet, lines);
        }
        self.0 = kept;
        unread
    }

    /// Keeps colours that are still wanted, and says whether any were.
    pub fn learn(&mut self, read: Vec<(Snippet, syntax::Lines)>) -> bool {
        let mut wanted = false;
        for (snippet, lines) in read {
            if let Some(slot) = self.0.get_mut(&snippet) {
                *slot = Some(lines);
                wanted = true;
            }
        }
        wanted
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn paint(&self, page: &[Block], file: Option<&Listing>) {
        for (snippet, rows) in snippets(page, file) {
            let Some(Some(lines)) = self.0.get(&snippet) else {
                continue;
            };
            // Code that stays in one colour has no lines here.
            let lines = lines.iter().map(Some).chain(std::iter::repeat(None));
            for ((row, line), tokens) in rows.iter().zip(snippet.1.lines()).zip(lines) {
                if let Some(cell) = row.cells.first().filter(|cell| cell.text == line) {
                    cell.tokens.replace(tokens.cloned().unwrap_or_default());
                }
            }
        }
    }
}

/// A code block that is still being read.
struct Code {
    opened: usize,
    language: String,
    rows: Option<Range<usize>>,
    text: String,
}

#[derive(Default)]
struct Inline<'a> {
    strong: usize,
    italic: usize,
    link: Option<pulldown_cmark::CowStr<'a>>,
}

impl Inline<'_> {
    fn append(&self, block: &mut Block, text: &str, source: Range<usize>, code: bool) {
        if text.is_empty() {
            return;
        }
        let cell = block.cell();
        let range = cell.push(text, source);
        if code {
            cell.code.push(range.clone());
        }
        if self.strong > 0 || self.italic > 0 {
            cell.emphasis.push((
                range.clone(),
                HighlightStyle {
                    color: (self.strong > 0).then(|| gpui::rgb(crate::theme::BRIGHT).into()),
                    font_weight: (self.strong > 0).then_some(FontWeight::SEMIBOLD),
                    font_style: (self.italic > 0).then_some(FontStyle::Italic),
                    ..Default::default()
                },
            ));
        }
        if let Some(url) = self.link.as_ref().filter(|s| !s.is_empty()) {
            if let Some((previous, target)) = cell.links.last_mut()
                && target == url.as_ref()
                && previous.end == range.start
            {
                previous.end = range.end;
            } else {
                cell.links.push((range, url.to_string()));
            }
        }
    }
}

pub(crate) fn parse(text: &str, brief: bool) -> Vec<Block> {
    let starts: Vec<_> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line = |byte: usize| starts.partition_point(|s| *s <= byte) - 1;
    let mut rows: Vec<_> = starts.iter().map(|_| Block::default()).collect();
    let mut inline = Inline::default();
    let mut lists = Vec::new();
    let mut quote = 0usize;
    let mut code: Option<Code> = None;
    let mut join = None;
    let mut table = None;
    let mut body_start = 0;
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    for (event, span) in Parser::new_ext(text, options).into_offset_iter() {
        let first = line(span.start);
        let i = join.unwrap_or(first);
        match event {
            Event::Start(Tag::MetadataBlock(_)) => {
                body_start = line(span.end.saturating_sub(1)) + 1
            }
            Event::Start(Tag::Heading { level, .. }) => rows[i].level = level as u8,
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => quote -= 1,
            Event::Start(Tag::List(number)) => lists.push(number),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                rows[i].marker = Some(if let Some(Some(n)) = lists.last_mut() {
                    let marker = format!("{n}.");
                    *n = n.saturating_add(1);
                    marker
                } else {
                    BULLET.into()
                });
            }
            Event::TaskListMarker(done) => rows[i].task = Some(done),
            Event::Start(Tag::Table(_)) => table = Some(i..line(span.end.saturating_sub(1)) + 1),
            Event::End(TagEnd::Table) => {
                if let Some(range) = table.take() {
                    let members = &mut rows[range];
                    let table = Rc::new(layout::Table::new(members));
                    for member in members {
                        member.table = Some(table.clone());
                    }
                }
            }
            Event::Start(Tag::TableHead) => rows[i].table_head = true,
            Event::Start(Tag::TableCell) => rows[i].cells.push(Rc::default()),
            Event::Start(Tag::Link { dest_url, .. }) => inline.link = Some(dest_url),
            Event::End(TagEnd::Link) => inline.link = None,
            Event::Start(Tag::Strong) => inline.strong += 1,
            Event::End(TagEnd::Strong) => inline.strong -= 1,
            Event::Start(Tag::Emphasis) => inline.italic += 1,
            Event::End(TagEnd::Emphasis) => inline.italic -= 1,
            Event::Start(Tag::CodeBlock(kind)) => {
                join = None;
                let language = match &kind {
                    CodeBlockKind::Fenced(info) => info
                        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{'))
                        .next()
                        .unwrap_or_default(),
                    CodeBlockKind::Indented => "",
                };
                rows[first].fence = matches!(kind, CodeBlockKind::Fenced(_));
                code = Some(Code {
                    opened: first,
                    language: language.to_owned(),
                    rows: None,
                    text: String::new(),
                });
            }
            Event::End(TagEnd::CodeBlock) => {
                let Some(code) = code.take() else { continue };
                let closed = line(span.end.saturating_sub(1));
                let range = code.rows.unwrap_or(code.opened..code.opened + 1);
                if rows[code.opened].fence && closed >= range.end {
                    rows[closed].fence = true;
                }
                rows[range.start].fenced = range.start > code.opened;
                rows[range.start].copy = Some(code.text);
                rows[range.start].language = code.language;
                rows[range.start].top = true;
                rows[range.end - 1].bottom = true;
                for row in &mut rows[range] {
                    row.well = true;
                    row.fence = false;
                }
            }
            Event::SoftBreak | Event::HardBreak if brief => {
                rows[i].cell().push(
                    if matches!(event, Event::SoftBreak) {
                        " "
                    } else {
                        "\n"
                    },
                    span,
                );
                join = Some(i);
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => join = None,
            Event::Code(value) => {
                let raw = &text[span.clone()];
                let ticks = raw.bytes().take_while(|c| *c == b'`').count();
                let mut from = span.start + ticks;
                let mut to = span.end - ticks;
                if from > to {
                    continue;
                }
                if text[from..to].starts_with(' ')
                    && text[from..to].ends_with(' ')
                    && !value.trim_matches(' ').is_empty()
                {
                    from += 1;
                    to -= 1;
                }
                for part in text[from..to].split_inclusive('\n') {
                    let row = &mut rows[join.unwrap_or_else(|| line(from))];
                    row.quote = quote > 0;
                    row.depth = lists.len();
                    let piece = part.trim_end_matches(['\r', '\n']);
                    if table.is_none() || !piece.contains("\\|") {
                        inline.append(row, piece, from..from + piece.len(), true);
                    } else {
                        let mut pos = from;
                        let start = row.cell().text.len();
                        let count = row.cell().code.len();
                        for bit in piece.split("\\|") {
                            if pos > from {
                                inline.append(row, "|", pos - 1..pos, true);
                            }
                            inline.append(row, bit, pos..pos + bit.len(), true);
                            pos += bit.len() + 2;
                        }
                        let cell = row.cell();
                        cell.code.truncate(count);
                        cell.code.push(start..cell.text.len());
                    }
                    from += part.len();
                }
            }
            Event::Text(s) | Event::InlineHtml(s) | Event::Html(s) => {
                if let Some(code) = &mut code {
                    if s.starts_with('\n') && text[..span.start].ends_with('\r') {
                        code.text.push('\r');
                    }
                    code.text.push_str(&s);
                    let start = code.rows.as_ref().map_or(first, |rows| rows.start);
                    code.rows = Some(start..line(span.end.saturating_sub(1)) + 1);
                }
                let mut from = span.start;
                for part in s.split_inclusive('\n') {
                    let row = &mut rows[join.unwrap_or_else(|| line(from))];
                    row.quote = quote > 0;
                    row.depth = lists.len();
                    let value = part.trim_end_matches(['\r', '\n']);
                    let to = if s.len() == span.len() {
                        from + value.len()
                    } else {
                        span.end
                    };
                    inline.append(row, value, from..to, false);
                    from += part.len();
                }
            }
            _ => {}
        }
    }
    if !brief {
        let mut previous = None;
        let mut blank = false;
        for (row, raw) in rows.iter_mut().zip(text.split('\n')).skip(body_start) {
            if row.empty() {
                blank |= raw.trim().is_empty();
                continue;
            }
            row.gap = match previous {
                _ if row.table_head => 18.,
                _ if row.level == 2 => 34.,
                Some((2, _)) => 8.,
                Some(_) if row.level == 3 => 22.,
                Some((3, _)) => 6.,
                Some((_, true)) if row.marker.is_some() => 7.,
                Some((level, _)) if blank || level > 0 || row.level > 0 => 13.,
                _ => 0.,
            };
            previous = Some((row.level, row.depth > 0));
            blank = false;
        }
    }
    rows
}

#[test]
fn prose_suffix_keeps_inline_styles_and_selects_original_unicode_bytes() {
    let source = "# Review\nEvidence: Café **Δ** [spec](ref.md#rule) `evenødd`\nVerdict:";
    let rows = parse(source, false);
    let start = source.find("Café").unwrap();
    let value = rows[1].prose_from(start);
    let cell = &value.cells[0];
    assert_eq!(cell.text, "Café Δ spec evenødd");
    assert_eq!(&cell.text[cell.emphasis[0].0.clone()], "Δ");
    assert_eq!(&cell.text[cell.code[0].clone()], "evenødd");
    assert_eq!(&cell.text[cell.links[0].0.clone()], "spec");
    assert_eq!(cell.links[0].1, "ref.md#rule");
    assert_eq!(cell.project(&(0..start)), None);
    for word in ["Café", "Δ", "spec", "evenødd"] {
        let at = source.find(word).unwrap();
        let visible = cell.project(&(at..at + word.len())).unwrap();
        assert_eq!(&cell.text[visible.clone()], word);
        assert_eq!(cell.source_offset(visible.start, false), Some(at));
        assert_eq!(cell.source_offset(visible.end, true), Some(at + word.len()));
    }
    assert!(rows[2].prose_from(source.len()).empty());
}

#[test]
fn escaped_entities_and_hidden_delimiters_keep_unicode_source_boundaries() {
    let source = "# \\* &amp; **Åé** [label](notes.md) `a\\|b`";
    let rows = parse(source, false);
    let cell = &rows[0].cells[0];
    assert_eq!(cell.text, "* & Åé label a\\|b");
    for (visible, raw) in [
        ("*", "*"),
        ("&", "&amp;"),
        ("Åé", "Åé"),
        ("label", "label"),
        ("a\\|b", "a\\|b"),
    ] {
        let start = cell.text.find(visible).unwrap();
        let range = cell.source_offset(start, false).unwrap()
            ..cell.source_offset(start + visible.len(), true).unwrap();
        assert_eq!(&source[range.clone()], raw);
        assert_eq!(cell.project(&range), Some(start..start + visible.len()));
    }
    let hidden = source.find("notes").unwrap();
    assert_eq!(cell.project(&(hidden..hidden + 5)), None);
    let escaped = source.find("amp").unwrap();
    assert!(!rows[0].shows(&(escaped..escaped + 3), source));
}

#[test]
fn tables_tasks_quotes_and_code_use_the_same_source_lines_in_both_pages() {
    let source =
        "- [x] **done**\n\n> *quoted*\n\nA | B\n--|--\nÅ | `a\\|b`\n\n~~~sh\r\nα\r\n\r\nβ\r\n~~~";
    for brief in [true, false] {
        let blocks = parse(source, brief);
        assert_eq!(blocks[0].task, Some(true));
        assert_eq!(
            blocks[0].cells[0].emphasis[0].1.font_weight,
            Some(FontWeight::SEMIBOLD)
        );
        assert!(blocks[2].quote);
        assert_eq!(
            blocks[2].cells[0].emphasis[0].1.font_style,
            Some(FontStyle::Italic)
        );
        assert!(blocks[4].table_head);
        assert!(blocks[5].empty());
        assert_eq!(blocks[6].cells[1].text, "a|b");
        assert_eq!(blocks[9].copy.as_deref(), Some("α\r\n\r\nβ\r\n"));
        assert_eq!(blocks[11].cells[0].text, "β");
        assert!(blocks[12].empty());
    }
}

// A block that loses its first row, its end or its Copy key would not look whole.
#[test]
fn a_code_block_starts_on_its_code_and_an_empty_one_keeps_a_row() {
    let shape = |source: &str| -> String {
        let row = |b: &Block| match (b.fence, b.well, b.top, b.bottom) {
            (true, false, ..) => '-',
            (false, true, true, true) => '=',
            (false, true, true, false) => '^',
            (false, true, false, true) => '_',
            (false, true, ..) => '|',
            _ => ' ',
        };
        let blocks = parse(source, false);
        for block in &blocks {
            assert_eq!(block.copy.is_some(), block.top, "{source}");
        }
        blocks.iter().map(row).collect()
    };
    for (source, rows) in [
        ("```go\na\n\nb\n```\nc", "-^|_- "),
        ("```\n```", "=-"),
        ("```\nopen", "-="),
        ("a\n\n    b\n    c", "  ^_"),
        ("- one\n  two\n  ```sh\n  a\n  ```", "  -=-"),
        ("> ```\n> a\n>\n> b\n> ```", "-^|_-"),
    ] {
        assert_eq!(shape(source), rows, "{source}");
    }
}
