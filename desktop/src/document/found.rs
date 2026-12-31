use super::*;
use crate::{artifacts::Field, ui::Found};

impl Reader {
    pub(super) fn hits(&self, line: usize) -> &[Range<usize>] {
        overlapping(&self.matches, &self.source.lines[line].span)
    }

    /// Whether the rendered line shows every match on it, rather than hiding one in its Markdown.
    pub(super) fn renders_hits(&self, line: usize) -> bool {
        let block = &self.source.blocks[line];
        let text = &self.source.doc.text;
        self.hits(line).iter().all(|hit| block.shows(hit, text))
    }

    /// Colours the matches on a line in the parts of it that a control shows, in order.
    /// Returns nothing if the parts leave a match out.
    pub(super) fn found(&self, line: usize, parts: &[&str]) -> Option<Vec<Found>> {
        self.colour(self.hits(line), parts)
    }

    pub(super) fn colour(&self, hits: &[Range<usize>], parts: &[&str]) -> Option<Vec<Found>> {
        let Some(pattern) = self.pattern.as_ref().filter(|_| !hits.is_empty()) else {
            return Some(parts.iter().map(|&part| part.into()).collect());
        };
        let active = self.matches.get(self.hit);
        let mut hits = hits.iter();
        let mut shown = Vec::new();
        for &part in parts {
            let mut text = Found::from(part);
            for at in pattern.find_iter(part) {
                let style = ui::match_style(Some(hits.next()?) == active);
                text.matches.push((at.range(), style));
            }
            shown.push(text);
        }
        hits.next().is_none().then_some(shown)
    }

    /// A finding's number and title.
    pub(super) fn finding(&self, item: &crate::artifacts::Item) -> Option<[Found; 2]> {
        let parts = self.found(item.lines.start, &[&item.id, &item.title])?;
        parts.try_into().ok()
    }

    /// A to-do's title and its saved note.
    pub(super) fn task(&self, item: &crate::artifacts::Item) -> Option<[Found; 2]> {
        let parts = self.found(item.lines.start, &[&item.title, &item.saved.note])?;
        parts.try_into().ok()
    }

    /// The name of a to-do's field, when the open to-do can draw it.
    pub(super) fn task_field(&self, field: &Field) -> Option<Found> {
        let at = field.lines.start;
        if self.pointed(at) {
            return None;
        }
        Some(self.found(at, &[&field.name, &field.value])?.swap_remove(0))
    }

    /// Shows the section that holds the current match, and no other that Find opened.
    pub(super) fn open_found_section(&mut self) {
        self.review.found = None;
        let a = &self.source.artifact;
        if a.kind != Some(crate::artifacts::Kind::Research) {
            return;
        }
        if let Some(hit) = self.matches.get(self.hit) {
            let line = self
                .source
                .lines
                .partition_point(|l| l.span.end <= hit.start);
            self.review.found = a.sections.iter().position(|s| s.lines.contains(&line));
        }
    }

    /// Ends a search. The section it opened stays, since someone may be reading it.
    pub fn end_find(&mut self) {
        self.review.expanded.extend(self.review.found);
        self.find("", 0);
    }
}
