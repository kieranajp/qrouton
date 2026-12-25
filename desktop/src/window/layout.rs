pub(super) const DIVIDER: f32 = 4.;
pub(super) const WORK_RIGHT: f32 = 8.;
pub(super) const COMPARISON: f32 = 620.;
const MIN_PANE: f32 = 320.;
const LARGE: f32 = 1908.;

#[derive(Clone, Copy)]
pub(crate) enum Divider {
    Rail,
    Work,
}

#[derive(Clone, Copy)]
struct Drag {
    divider: Divider,
    pointer: f32,
    start: Layout,
}

#[derive(Default)]
pub(super) struct Preferences {
    rail: Option<f32>,
    work_fraction: Option<f32>,
    held_work: Option<f32>,
    drag: Option<Drag>,
    viewport: Option<Viewport>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Viewport {
    pub width: f32,
    pub native_inset: f32,
    pub comparison: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub rail: f32,
    pub work: f32,
    pub agent: f32,
    pub stacked: bool,
}

impl Viewport {
    pub fn expanded(self) -> bool {
        self.width >= 1100.
    }

    pub fn large(self) -> bool {
        self.width >= LARGE
    }

    fn room(self, rail: f32) -> f32 {
        self.width - rail - WORK_RIGHT - DIVIDER
    }

    fn automatic(self, room: f32) -> f32 {
        if self.comparison {
            return (room - 440.).clamp(COMPARISON, 750.);
        }
        let progress = ((self.width - 1440.) / (LARGE - 1440.)).clamp(0., 1.);
        (room * 0.57).min(640. + 20. * progress)
    }
}

impl Preferences {
    pub fn reconcile(&mut self, viewport: Viewport) {
        if self.viewport != Some(viewport) {
            self.viewport = Some(viewport);
            self.held_work = None;
            self.end();
        }
    }

    pub fn layout(&self, viewport: Viewport) -> Layout {
        let rail = if viewport.expanded() {
            self.rail.unwrap_or(262.)
        } else {
            66f32.max(viewport.native_inset)
        };
        let room = viewport.room(rail);
        if viewport.width < 760. || room < MIN_PANE * 2. {
            let agent = (viewport.width - rail).max(0.);
            return Layout {
                rail,
                agent,
                work: (agent - WORK_RIGHT).max(0.),
                stacked: true,
            };
        }
        let work = self
            .work_fraction
            .map(|fraction| room * fraction)
            .or(self.held_work)
            .unwrap_or_else(|| viewport.automatic(room))
            .round()
            .clamp(MIN_PANE, room - MIN_PANE);
        Layout {
            rail,
            work,
            agent: room - work,
            stacked: false,
        }
    }

    pub fn begin(&mut self, divider: Divider, pointer: f32) {
        let Some(viewport) = self.viewport else {
            return;
        };
        let start = self.layout(viewport);
        if !start.stacked && (viewport.expanded() || matches!(divider, Divider::Work)) {
            self.drag = Some(Drag {
                divider,
                pointer,
                start,
            });
        }
    }

    pub fn end(&mut self) {
        self.drag = None;
    }

    pub fn drag_to(&mut self, pointer: f32) -> bool {
        let (Some(drag), Some(viewport)) = (self.drag, self.viewport) else {
            return false;
        };
        let delta = pointer - drag.pointer;
        let start = drag.start;
        match drag.divider {
            Divider::Rail => {
                let max = (start.rail + start.agent - MIN_PANE).min(360.);
                let rail = (start.rail + delta).round().clamp(160., max);
                self.rail = Some(rail);
                if self.work_fraction.is_some() {
                    self.work_fraction = Some(start.work / viewport.room(rail));
                } else {
                    self.held_work = Some(start.work);
                }
            }
            Divider::Work => {
                let room = viewport.room(start.rail);
                self.work_fraction =
                    Some((start.work - delta).clamp(MIN_PANE, room - MIN_PANE) / room);
                self.held_work = None;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport(width: f32) -> Viewport {
        Viewport {
            width,
            native_inset: 0.,
            comparison: false,
        }
    }

    #[test]
    fn automatic_work_matches_both_boards_and_gives_way_to_comparison() {
        let prefs = Preferences::default();
        for (width, work) in [(1440., 640.), (1674., 650.), (1908., 660.), (2300., 660.)] {
            let layout = prefs.layout(viewport(width));
            assert_eq!((layout.rail, layout.work), (262., work));
            assert_eq!(
                layout.agent + layout.rail + work + DIVIDER + WORK_RIGHT,
                width
            );
        }
        let comparison = Viewport {
            comparison: true,
            ..viewport(1440.)
        };
        assert_eq!(prefs.layout(comparison).work, 726.);
    }

    #[test]
    fn a_rail_drag_holds_automatic_work_until_the_next_resize() {
        let mut prefs = Preferences::default();
        let initial = viewport(1100.);
        prefs.reconcile(initial);
        prefs.begin(Divider::Rail, 259.);
        prefs.drag_to(800.);
        prefs.end();
        prefs.reconcile(initial);
        let held = prefs.layout(initial);
        assert_eq!((held.work, held.agent), (471., 320.));
        prefs.reconcile(viewport(1440.));
        assert_eq!(prefs.layout(viewport(1440.)).work, 640.);
        prefs.reconcile(initial);
        assert_eq!(prefs.layout(initial).work, 451.);
    }

    #[test]
    fn either_drag_order_preserves_the_other_edge_and_restores_both_after_stacking() {
        let mut prefs = Preferences::default();
        let wide = viewport(1440.);
        prefs.reconcile(wide);
        for (edge, delta, rail, work) in [
            (Divider::Rail, -500., 160., 640.),
            (Divider::Work, 200., 160., 440.),
            (Divider::Rail, 500., 360., 440.),
        ] {
            prefs.begin(edge, 10.);
            prefs.drag_to(10. + delta);
            prefs.end();
            let layout = prefs.layout(wide);
            assert_eq!((layout.rail, layout.work), (rail, work));
        }
        prefs.begin(Divider::Rail, 359.);
        for (width, rail, stacked) in [
            (1100., 360., false),
            (1099., 66., false),
            (760., 66., false),
            (759., 66., true),
        ] {
            let view = viewport(width);
            prefs.reconcile(view);
            let layout = prefs.layout(view);
            assert_eq!((layout.rail, layout.stacked), (rail, stacked));
            assert!(!prefs.drag_to(200.));
        }
        let inset = prefs.layout(Viewport {
            native_inset: 115.,
            ..viewport(760.)
        });
        assert!(inset.stacked);
        assert_eq!(inset.rail, 115.);
        prefs.reconcile(wide);
        let restored = prefs.layout(wide);
        assert_eq!((restored.rail, restored.work), (360., 440.));
    }
}
