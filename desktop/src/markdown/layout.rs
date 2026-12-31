use super::{Block, Cell};
use crate::theme::*;
use gpui::{FontWeight, HighlightStyle, Pixels, Point, TextLayout, TextStyle, Window, px};
use std::{cell::RefCell, ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

pub(super) const INLINE: Metrics = Metrics(13., 18.);
pub(super) const HEADER: Metrics = Metrics(13., 21.);
pub(super) const GAP: f32 = 16.;
pub(super) const PAD: f32 = 6.;

#[derive(Default, Clone)]
pub(crate) struct Layout(Rc<RefCell<Vec<(Range<usize>, TextLayout, Pixels)>>>);

/// The index in the whole text of one in the text drawn, which may have lost its start.
fn whole(drawn: usize, shown: usize, len: usize) -> usize {
    if shown == len {
        drawn
    } else if drawn < "…".len() {
        0
    } else {
        (drawn + len).saturating_sub(shown)
    }
}

impl Layout {
    pub(super) fn push(&self, range: Range<usize>, layout: &TextLayout, height: Pixels) {
        self.0.borrow_mut().push((range, layout.clone(), height));
    }

    pub fn index_for_position(&self, point: Point<Pixels>) -> Result<usize, usize> {
        let fragments = self.0.borrow();
        let mut edge = 0;
        for (range, text, height) in fragments.iter() {
            let start = &range.start;
            if *height == px(0.) {
                let index = |i| whole(i, text.len(), range.len());
                return text.index_for_position(point).map(index).map_err(index);
            }
            let b = text.bounds();
            if point.y < b.center().y - *height / 2. {
                return Err(edge);
            }
            if point.y < b.center().y + *height / 2. {
                if point.x < b.left() {
                    return Err(*start);
                }
                if point.x < b.right() {
                    return text
                        .index_for_position(gpui::point(point.x, b.center().y))
                        .map(|i| start + i)
                        .map_err(|i| start + i);
                }
            }
            edge = start + text.len();
        }
        Err(edge)
    }

    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        let fragments = self.0.borrow();
        let (range, text, _) = fragments
            .iter()
            .rev()
            .find(|(range, _, _)| range.start <= index)?;
        // Counted from the end, since a line cut short loses its start.
        let after = range.len().saturating_sub(index - range.start);
        text.position_for_index(text.len().saturating_sub(after))
    }
}

pub(super) struct Table {
    rows: Vec<Vec<Rc<Cell>>>,
    /// Which columns hold only numbers under their heading.
    pub(super) numeric: Vec<bool>,
    widths: RefCell<Option<Rc<Widths>>>,
}

fn number(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit()) && text.replace(',', "").parse::<f64>().is_ok()
}

impl Table {
    pub(super) fn new(rows: &[Block]) -> Self {
        let rows: Vec<_> = rows
            .iter()
            .filter(|r| !r.cells.is_empty())
            .map(|r| r.cells.clone())
            .collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
        let numeric = |j: usize| {
            let cells = rows.iter().skip(1).filter_map(|row| row.get(j));
            let mut filled = cells.map(|c| c.text.trim()).filter(|t| !t.is_empty());
            filled.next().is_some_and(number) && filled.all(number)
        };
        Self {
            numeric: (0..columns).map(numeric).collect(),
            rows,
            widths: Default::default(),
        }
    }

    pub(super) fn widths(&self, window: &Window) -> Rc<Widths> {
        let mut style = window.text_style();
        self.measure(window.rem_size(), |cell, header| {
            style.font_size = units(if header { HEADER.0 } else { PROSE.0 }).into();
            style.font_weight = if header {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            };
            natural(cell, &style, window)
        })
    }

    fn measure(&self, rem: Pixels, mut measure: impl FnMut(&Cell, bool) -> Pixels) -> Rc<Widths> {
        let mut cache = self.widths.borrow_mut();
        if let Some(entry) = cache.as_ref()
            && entry.rem == rem
        {
            return entry.clone();
        }
        let mut natural = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            for (j, cell) in row.iter().enumerate() {
                let w = measure(cell, i == 0);
                if j == natural.len() {
                    natural.push(w);
                } else {
                    natural[j] = natural[j].max(w);
                }
            }
        }
        let entry = Rc::new(Widths {
            rem,
            natural,
            allocated: Default::default(),
        });
        *cache = Some(entry.clone());
        entry
    }
}

pub(super) struct Widths {
    rem: Pixels,
    natural: Vec<Pixels>,
    allocated: RefCell<Option<(Pixels, Rc<Vec<Pixels>>)>>,
}

impl Widths {
    pub(super) fn at(&self, width: Pixels) -> Rc<Vec<Pixels>> {
        let mut allocated = self.allocated.borrow_mut();
        if let Some((w, columns)) = allocated.as_ref()
            && *w == width
        {
            return columns.clone();
        }
        let columns = Rc::new(columns(
            &self.natural,
            width,
            units(1.).to_pixels(self.rem) / px(1.),
        ));
        *allocated = Some((width, columns.clone()));
        columns
    }
}

fn columns(natural: &[Pixels], width: Pixels, scale: f32) -> Vec<Pixels> {
    let count = natural.len();
    let mut left = width - px(GAP) * scale * count.saturating_sub(1) as f32;
    if left < px(40.) * scale * count as f32 {
        return Vec::new();
    }
    let wanted: Pixels = natural.iter().map(|w| w.ceil()).sum();
    if wanted <= left {
        let share = (left - wanted) / count.max(1) as f32;
        return natural.iter().map(|w| w.ceil() + share).collect();
    }
    let mut widths = Vec::with_capacity(count);
    for (i, &want) in natural.iter().enumerate() {
        let remaining = (count - i - 1) as f32;
        let reserve = (px(96.) * scale).min(left / (remaining + 1.));
        let w = if remaining == 0. {
            left
        } else {
            want.ceil().min(left - reserve * remaining)
        };
        widths.push(w);
        left -= w;
    }
    widths
}

pub(super) fn highlights(
    styles: &[(Range<usize>, HighlightStyle)],
    range: Range<usize>,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> + '_ {
    let start = styles.partition_point(|(r, _)| r.end <= range.start);
    styles[start..]
        .iter()
        .take_while(move |(r, _)| r.start < range.end)
        .map(move |(r, style)| {
            (
                r.start.saturating_sub(range.start)..r.end.min(range.end) - range.start,
                *style,
            )
        })
}

fn advance(
    cell: &Cell,
    range: Range<usize>,
    code: bool,
    style: &TextStyle,
    window: &Window,
) -> Pixels {
    let text = &cell.text[range.clone()];
    let mut runs = Vec::new();
    let mut at = 0;
    for (r, highlight) in highlights(&cell.emphasis, range) {
        if at < r.start {
            runs.push(style.to_run(r.start - at));
        }
        runs.push(style.clone().highlight(highlight).to_run(r.len()));
        at = r.end;
    }
    if at < text.len() {
        runs.push(style.to_run(text.len() - at));
    }
    let size = if code {
        let font = mono_font();
        for run in &mut runs {
            run.font.family = font.family.clone();
            run.font.features = font.features.clone();
        }
        pixels(window, INLINE.0)
    } else {
        style.font_size.to_pixels(window.rem_size())
    };
    window
        .text_system()
        .layout_line(text.to_owned(), size, &runs, None)
        .width
}

fn slices(cell: &Cell) -> impl Iterator<Item = (Range<usize>, bool)> + '_ {
    let mut pos = 0;
    cell.code
        .iter()
        .cloned()
        .chain(std::iter::once(cell.text.len()..cell.text.len()))
        .flat_map(move |code| {
            let plain = pos..code.start;
            pos = code.end;
            [(plain, false), (code, true)]
        })
        .filter(|(range, _)| !range.is_empty())
}

fn natural(cell: &Cell, style: &TextStyle, window: &Window) -> Pixels {
    slices(cell)
        .map(|(r, code)| {
            advance(cell, r, code, style, window)
                + if code {
                    pixels(window, PAD * 2.)
                } else {
                    px(0.)
                }
        })
        .sum()
}

#[derive(Debug, PartialEq)]
pub(crate) struct Piece {
    pub range: Range<usize>,
    pub code: bool,
    pub line: usize,
}

#[derive(Clone)]
pub(super) struct Cache {
    marks: Vec<usize>,
    width: Pixels,
    rem: Pixels,
    pieces: Rc<Vec<Piece>>,
}

impl Cell {
    pub(super) fn pieces(
        &self,
        width: Pixels,
        style: &TextStyle,
        window: &Window,
        marks: &[usize],
    ) -> Rc<Vec<Piece>> {
        let rem = window.rem_size();
        let mut cache = self.flow.borrow_mut();
        if let Some(entry) = cache.as_ref()
            && entry.marks == marks
            && entry.width == width
            && entry.rem == rem
        {
            return entry.pieces.clone();
        }
        let pieces = Rc::new(wrap(self, width, pixels(window, PAD), marks, |r, code| {
            advance(self, r, code, style, window)
        }));
        *cache = Some(Cache {
            marks: marks.to_vec(),
            width,
            rem,
            pieces: pieces.clone(),
        });
        pieces
    }
}

fn append(result: &mut Vec<Piece>, range: Range<usize>, code: bool, line: usize, marks: &[usize]) {
    if let Some(last) = result.last_mut()
        && !code
        && !last.code
        && !marks.contains(&range.start)
        && last.line == line
    {
        last.range.end = range.end;
    } else {
        result.push(Piece { range, code, line });
    }
}

pub(crate) fn wrap(
    cell: &Cell,
    width: Pixels,
    pad: Pixels,
    marks: &[usize],
    mut measure: impl FnMut(Range<usize>, bool) -> Pixels,
) -> Vec<Piece> {
    let mut result = Vec::new();
    let mut used = px(0.);
    let mut line = 0;
    let mut space = None;
    for (range, code) in slices(cell) {
        let mut start = range.start;
        while start < range.end {
            let limit = marks
                .iter()
                .copied()
                .find(|&at| at > start)
                .unwrap_or(range.end)
                .min(range.end);
            let rest = &cell.text[start..limit];
            if !code && rest.starts_with('\n') {
                line += 1;
                used = px(0.);
                start += 1;
                space = None;
                continue;
            }
            if !code && rest.starts_with(char::is_whitespace) {
                let n = rest
                    .find(|c: char| c == '\n' || !c.is_whitespace())
                    .unwrap_or(rest.len());
                if used > px(0.) {
                    space = Some((start, measure(start..start + n, false)));
                }
                start += n;
                continue;
            }
            let end = if code {
                limit
            } else {
                start + rest.find(char::is_whitespace).unwrap_or(rest.len())
            };
            let inset = if code { pad * 2. } else { px(0.) };
            let mark = if marks.contains(&start) {
                pad * ((MARK_COLUMN + PAD) / PAD)
            } else {
                px(0.)
            };
            let mut size = measure(start..end, code) + inset + mark;
            let gap = space.take();
            if used > px(0.) && used + gap.map_or(px(0.), |(_, w)| w) + size > width {
                line += 1;
                used = px(0.);
            } else if let Some((before, w)) = gap {
                append(&mut result, before..start, false, line, marks);
                used += w;
            }
            if size > width {
                let base = start;
                let mut split = None;
                size = inset + mark;
                for (offset, g) in cell.text[start..end].grapheme_indices(true) {
                    let i = base + offset;
                    let w = measure(i..i + g.len(), code);
                    if i > start && size + w > width {
                        let (at, advance) = split.take().unwrap_or((i, size));
                        append(&mut result, start..at, code, line, marks);
                        line += 1;
                        start = at;
                        size = size - advance + inset;
                        if i > at && size + w > width {
                            append(&mut result, at..i, code, line, marks);
                            line += 1;
                            start = i;
                            size = inset;
                        }
                    }
                    size += w;
                    if code && matches!(g, "/" | "-") && size >= width / 2. {
                        split = Some((i + g.len(), size));
                    }
                }
            }
            append(&mut result, start..end, code, line, marks);
            used += size;
            start = end;
        }
    }
    if marks.is_empty()
        && !cell.code.is_empty()
        && let [.., prev, last] = result.as_mut_slice()
        && !prev.code
        && !last.code
        && last.line == prev.line + 1
        && !cell.text[prev.range.end..last.range.start].contains('\n')
        && !cell.text[last.range.clone()].contains(char::is_whitespace)
        && let Some((before, word)) = cell.text[prev.range.clone()].rsplit_once(char::is_whitespace)
        && !before.is_empty()
        && measure(prev.range.end - word.len()..last.range.end, false) <= width
    {
        last.range.start = prev.range.end - word.len();
        prev.range.end = prev.range.start + before.len();
    }
    result
}

#[test]
fn padded_code_moves_intact_and_splits_only_at_path_or_grapheme_boundaries() {
    let pieces = |input: &str, width| {
        let blocks = super::parse(input, false);
        let cell = &blocks[0].cells[0];
        wrap(cell, px(width), px(1.), &[], |r, _| {
            px(cell.text[r].graphemes(true).count() as f32)
        })
        .into_iter()
        .filter(|p| p.code)
        .map(|p| (p.line, cell.text[p.range].to_owned()))
        .collect::<Vec<_>>()
    };
    let input = "a `e\u{301}β`";
    assert_eq!(pieces(input, 6.), [(0, "e\u{301}β".into())]);
    assert_eq!(pieces(input, 5.), [(1, "e\u{301}β".into())]);
    assert_eq!(pieces(input, 3.), [(1, "e\u{301}".into()), (2, "β".into())]);
    assert_eq!(
        pieces("`harbour/payments-api`", 12.),
        [
            (0, "harbour/".into()),
            (1, "payments-".into()),
            (2, "api".into())
        ]
    );
}

#[test]
fn late_rows_size_the_whole_table_once_per_scale_and_narrow_columns_stack() {
    let blocks = super::parse(
        &format!(
            "A|B|C\n---|---|---\n{}longest|role|work",
            "a|b|c\n".repeat(200)
        ),
        false,
    );
    let table = blocks[0].table.as_ref().unwrap();
    let measure = |rem| table.measure(px(rem), |cell, _| px(cell.text.len() as f32 * rem / 2.));
    let widths = measure(16.);
    assert_eq!(
        widths.at(px(392.)).as_slice(),
        [px(136.), px(112.), px(112.)]
    );
    let cached = table.measure(px(16.), |_, _| panic!("remeasured on resize"));
    assert_eq!(cached.at(px(155.)).as_slice(), [px(57.), px(33.), px(33.)]);
    assert!(cached.at(px(150.)).is_empty());
    assert_eq!(
        measure(20.).at(px(400.)).as_slice(),
        [px(140.), px(110.), px(110.)]
    );
    // Without room for all of them, the last column takes what the others leave.
    let tight = columns(&[px(300.), px(50.), px(300.)], px(400.), 1.);
    assert_eq!(tight, [px(176.), px(50.), px(142.)]);
}

// Catches a heading left over the far side of its numbers, or words pushed to the right.
#[test]
fn a_column_of_numbers_aligns_right_with_its_heading() {
    let source =
        "Step|Today|Empty|Mixed|Big\n-|-|-|-|-\nFee|0.32||1|1,200\nPaid|10.76||none|3\nLeft|||2|";
    let blocks = super::parse(source, false);
    let numeric = &blocks[0].table.as_ref().unwrap().numeric;
    assert_eq!(numeric, &[false, true, false, false, true]);
}

#[test]
fn brief_preserves_an_explicit_break_before_a_single_word() {
    let blocks = super::parse("`x` one two  \nthree", true);
    let cell = &blocks[0].cells[0];
    let pieces = wrap(cell, px(100.), px(1.), &[], |r, _| px(r.len() as f32));
    let last = pieces.last().unwrap();
    assert_eq!((last.line, &cell.text[last.range.clone()]), (1, "three"));
}

// Catches a selection that starts at the wrong letter, or inside one, on a path cut at its start.
#[test]
fn a_line_that_lost_its_start_still_counts_from_the_whole() {
    let full = "docs/é/plan.md";
    let shown = "…/plan.md";
    let at = |drawn| whole(drawn, shown.len(), full.len());
    assert_eq!(at(0), 0);
    assert_eq!(&full[at("…".len())..], "/plan.md");
    assert_eq!(at(shown.len()), full.len());
    assert_eq!(whole(4, full.len(), full.len()), 4);
}
