use super::*;
use qrouton_rpc::v1::{LineInterval, ViewportReport};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Measurement {
    selected: Option<String>,
    last: Option<ViewportReport>,
    /// Set while the window has refused the last report, so that the next snapshot retries it.
    pub owed: bool,
    visible_lines: Rc<RefCell<Vec<usize>>>,
}

impl Measurement {
    pub fn select(&mut self, view: &View) {
        let selected = view.selected_tab().filter(|id| {
            view.selected_kind() == "document"
                && view
                    .documents
                    .get(*id)
                    .is_some_and(|d| d.format != "assets")
        });
        if self.selected.as_deref() != selected {
            self.last = None;
            self.owed = false;
            self.selected = selected.map(str::to_owned);
        }
    }

    pub fn begin(&self) {
        self.visible_lines.borrow_mut().clear();
    }

    pub fn line(&self, id: &str, scroll: &ListState, index: usize) -> impl IntoElement + use<> {
        let selected = self.selected.as_deref() == Some(id);
        let visible = self.visible_lines.clone();
        let scroll = scroll.clone();
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, _, _| {
                let viewport = scroll.viewport_bounds();
                if selected
                    && bounds.size.height > px(0.)
                    && bounds.bottom() > viewport.top()
                    && bounds.top() < viewport.bottom()
                {
                    visible.borrow_mut().push(index);
                }
            },
        )
        .absolute()
        .inset_0()
    }

    /// Returns the report for a painted document unless it matches the last one.
    fn measure(&mut self, reader: &Reader) -> Option<ViewportReport> {
        let source = &reader.source;
        let scroll = &reader.scroll;
        let viewport = scroll.viewport_bounds();
        let mut report = ViewportReport {
            epoch: source.doc.viewport_epoch,
            selected: true,
            available: viewport.size.height > px(0.),
            ..Default::default()
        };
        let expanded = reader.drawings.full;
        for i in self.visible_lines.borrow_mut().drain(..) {
            if expanded.is_some() || source.lines[i].span.is_empty() && !source.blocks[i].well {
                continue;
            }
            let end = source
                .artifact
                .diagrams
                .iter()
                .find(|block| block.start == i && reader.shows_drawing(block))
                .map_or(i + 1, |b| b.end);
            include(&mut report.intervals, i + 1, end);
        }
        if let Some(full) = expanded
            && let Some(block) = source.artifact.diagrams.iter().find(|b| b.start == full)
        {
            include(&mut report.intervals, full + 1, block.end);
        }
        if self.last.as_ref() == Some(&report) {
            return None;
        }
        self.last = Some(report.clone());
        self.owed = false;
        Some(report)
    }
}

impl Workspace {
    pub fn refuse_report(&mut self) {
        self.measurement.last = None;
        self.measurement.owed = true;
    }
    fn measure(&mut self, id: &str) -> Option<ViewportReport> {
        let reader = self.readers.get(id)?;
        if self.measurement.selected.as_deref() != Some(id) {
            return None;
        }
        self.measurement.measure(reader)
    }
}

fn include(intervals: &mut Vec<LineInterval>, line: usize, end: usize) {
    let mut next = LineInterval {
        line: line as i32,
        to: end as i32,
    };
    let start = intervals.partition_point(|prev| prev.to + 1 < next.line);
    let stop = intervals.partition_point(|prev| prev.line <= next.to + 1);
    if start < stop {
        next.line = next.line.min(intervals[start].line);
        next.to = next.to.max(intervals[stop - 1].to);
    }
    intervals.splice(start..stop, [next]);
}

pub(super) fn observe(id: String, cx: &Context<DocumentPane>) -> impl IntoElement + use<> {
    let pane = cx.weak_entity();
    gpui::canvas(
        |_, _, _| (),
        move |_, _, _, cx| {
            let _ = pane.update(cx, |pane, cx| {
                if let Some(report) = pane.workspace.measure(&id) {
                    cx.emit(Event::Viewport(id, report));
                }
            });
        },
    )
    .absolute()
    .size_0()
}
