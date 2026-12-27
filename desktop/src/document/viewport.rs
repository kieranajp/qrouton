use super::*;
use crate::session::Action;
use qrouton_rpc::v1::{LineInterval, ViewportReport};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Measurement {
    selected: Option<String>,
    last: RefCell<Option<ViewportReport>>,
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
            self.last.take();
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

    fn measure(&self, window: &Workbench, id: &str) {
        let workspace = window.reader.workspace.borrow();
        let Some(reader) = workspace.readers.get(id) else {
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
                window
                    .reader
                    .workspace
                    .borrow()
                    .measurement
                    .measure(window, &id)
            });
        },
    )
    .absolute()
    .size_0()
}
