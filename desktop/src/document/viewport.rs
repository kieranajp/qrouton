use super::*;
use crate::session::Action;
use qrouton_rpc::v1::{LineInterval, ViewportReport};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Measurement {
    selected: Option<String>,
    last: RefCell<Option<ViewportReport>>,
    task_lines: Rc<RefCell<Vec<usize>>>,
}

impl Measurement {
    pub fn select(&mut self, view: &View) {
        let selected = view
            .selected_tab()
            .filter(|id| view.documents.contains_key(*id));
        if self.selected.as_deref() != selected {
            self.last.take();
            self.selected = selected.map(str::to_owned);
        }
    }

    pub fn task_line(&self, scroll: &ListState, index: usize) -> impl IntoElement + use<> {
        let visible = self.task_lines.clone();
        let scroll = scroll.clone();
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, _, _| {
                let viewport = scroll.viewport_bounds();
                if bounds.bottom() > viewport.top() && bounds.top() < viewport.bottom() {
                    visible.borrow_mut().push(index);
                }
            },
        )
        .absolute()
        .inset_0()
    }

    fn measure(&self, window: &Workbench, id: &str) {
        let Some(reader) = window.workspace.readers.get(id) else {
            return;
        };
        if self.selected.as_deref() != Some(id) {
            return;
        }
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
        let first = scroll.logical_scroll_top().item_ix;
        for i in first..source.lines.len() {
            let Some(bounds) = scroll.bounds_for_item(i) else {
                break;
            };
            if bounds.top() >= viewport.bottom() {
                break;
            }
            let i = reader.source_line(i);
            if bounds.bottom() <= viewport.top()
                || bounds.size.height <= px(0.)
                || source.lines[i].span.is_empty() && !source.blocks.get(i).is_some_and(|b| b.well)
            {
                continue;
            }
            if expanded.is_some() {
                break;
            }
            let end = source
                .artifact
                .diagrams
                .iter()
                .find(|block| block.start == i && reader.shows_drawing(block))
                .map_or(i + 1, |b| b.end);
            include(&mut report.intervals, i + 1, end);
        }
        for i in self.task_lines.borrow_mut().drain(..) {
            if expanded.is_none() {
                include(&mut report.intervals, i + 1, i + 1);
            }
        }
        if let Some(full) = expanded
            && let Some(block) = source.artifact.diagrams.iter().find(|b| b.start == full)
        {
            include(&mut report.intervals, full + 1, block.end);
        }
        let mut last = self.last.borrow_mut();
        if last.as_ref() != Some(&report)
            && window
                .commands
                .send(&window.view, Action::Viewport(id.into(), report.clone()))
        {
            *last = Some(report);
        }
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

pub(super) fn observe(id: String, cx: &Context<Workbench>) -> impl IntoElement {
    let owner = cx.weak_entity();
    gpui::canvas(
        |_, _, _| (),
        move |_, _, _, cx| {
            let _ = owner.read_with(cx, |window, _| {
                window.workspace.measurement.measure(window, &id)
            });
        },
    )
    .absolute()
    .size_0()
}
