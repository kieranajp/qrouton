use crate::theme::*;
use gpui::{Div, FontWeight, HighlightStyle, StyledText, UnderlineStyle, prelude::*, px, rgb};
use std::ops::Range;

pub fn heading(el: Div, level: u8) -> Div {
    match level {
        1 => heading_text(TITLE.apply(el)),
        2 => heading_text(DIALOG_TITLE.apply(el)),
        _ => PROSE
            .apply(el)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(BRIGHT)),
    }
}

pub fn underline() -> UnderlineStyle {
    UnderlineStyle {
        thickness: px(1.),
        ..Default::default()
    }
}

pub fn inline(
    text: &str,
    code: &[Range<usize>],
    marks: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
) -> StyledText {
    let styled = StyledText::new(text.to_owned());
    if code.is_empty() {
        return styled.with_highlights(marks);
    }
    let edges = code
        .iter()
        .cloned()
        .map(|range| (range, HighlightStyle::default()));
    let runs = gpui::combine_highlights(edges, marks).map(|(range, mut style)| {
        let i = code.partition_point(|c| c.end <= range.start);
        if code.get(i).is_some_and(|c| c.contains(&range.start)) {
            style.background_color.get_or_insert(rgb(WELL).into());
        }
        (range, style)
    });
    styled
        .with_highlights(runs)
        .with_font_family_overrides(code.iter().cloned().map(|r| (r, mono_font().family)))
}
