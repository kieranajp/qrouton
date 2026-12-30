pub(super) fn pane<T: gpui::Render + 'static>(
    view: &gpui::Entity<T>,
    window: &gpui::Window,
) -> gpui::AnyElement {
    use gpui::{IntoElement, Styled};
    // GPUI rebuilds the accessibility tree from fresh paint callbacks each frame.
    if window.is_a11y_active() {
        view.clone().into_any_element()
    } else {
        view.clone()
            .cached(gpui::StyleRefinement::default().size_full())
            .into_any_element()
    }
}

pub(super) fn fill<T: gpui::Render + 'static>(
    view: &gpui::Entity<T>,
    window: &gpui::Window,
) -> gpui::Div {
    use gpui::{ParentElement, Styled};
    gpui::div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(pane(view, window))
}

pub(super) const DIVIDER: f32 = 4.;
pub(super) const WORK_RIGHT: f32 = 8.;
pub(super) const COMPARISON: f32 = 620.;
const MIN_PANE: f32 = 320.;
const ICON_RAIL: f32 = 66.;
/// Rows have room for all their words from here. Any narrower and the rail shows only crumbs.
const MIN_RAIL: f32 = 220.;
const SNAP_TRAVEL: f32 = 8.;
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
    snap_at: f32,
}

#[derive(Clone, Copy)]
enum Rail {
    Icons,
    Expanded(f32),
}

impl Default for Rail {
    fn default() -> Self {
        Self::Expanded(262.)
    }
}

#[derive(Default)]
pub(super) struct Preferences {
    rail: Rail,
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
    pub fn resizable_rail(self) -> bool {
        self.width >= 1100.
    }

    pub fn large(self) -> bool {
        self.width >= LARGE
    }

    fn icon_rail(self) -> f32 {
        ICON_RAIL.max(self.native_inset)
    }

    pub(super) fn room(self, rail: f32) -> f32 {
        self.width - rail - WORK_RIGHT - DIVIDER
    }

    fn max_work(self, rail: f32) -> f32 {
        // Leave enough room to reopen a manually collapsed rail.
        let reserved = if self.resizable_rail() {
            rail.max(MIN_RAIL)
        } else {
            rail
        };
        self.room(reserved) - MIN_PANE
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

    #[cfg(test)]
    pub fn collapse(&mut self) {
        self.rail = Rail::Icons;
    }

    pub fn expanded_width(&self, viewport: Viewport) -> Option<f32> {
        match self.rail {
            Rail::Expanded(width) if viewport.resizable_rail() => Some(width),
            _ => None,
        }
    }

    pub fn layout(&self, viewport: Viewport) -> Layout {
        let rail = self
            .expanded_width(viewport)
            .unwrap_or_else(|| viewport.icon_rail());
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
            .clamp(MIN_PANE, viewport.max_work(rail));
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
        if !start.stacked && (viewport.resizable_rail() || matches!(divider, Divider::Work)) {
            self.drag = Some(Drag {
                divider,
                pointer,
                start,
                snap_at: start.rail.min(MIN_RAIL),
            });
        }
    }

    pub fn end(&mut self) {
        self.drag = None;
    }

    pub fn drag_to(&mut self, pointer: f32) -> bool {
        let (Some(drag), Some(viewport)) = (self.drag.as_mut(), self.viewport) else {
            return false;
        };
        let delta = pointer - drag.pointer;
        let start = drag.start;
        match drag.divider {
            Divider::Rail => {
                let max = (start.rail + start.agent - MIN_PANE).clamp(MIN_RAIL, 360.);
                let target = (start.rail + delta).round();
                let icons = viewport.icon_rail();
                // Follow reversals inside the snap gap so reopening takes only a short pull.
                let threshold = match self.rail {
                    Rail::Icons => drag.snap_at + SNAP_TRAVEL,
                    Rail::Expanded(_) => drag.snap_at,
                };
                let rail = if target <= icons || target < threshold {
                    drag.snap_at = drag.snap_at.min(target).max(icons);
                    self.rail = Rail::Icons;
                    icons
                } else {
                    drag.snap_at = if target >= MIN_RAIL {
                        MIN_RAIL
                    } else {
                        drag.snap_at.max(target - SNAP_TRAVEL)
                    };
                    let width = target.clamp(MIN_RAIL, max);
                    self.rail = Rail::Expanded(width);
                    width
                };
                if self.work_fraction.is_some() {
                    self.work_fraction = Some(start.work / viewport.room(rail));
                } else {
                    self.held_work = Some(start.work);
                }
            }
            Divider::Work => {
                let room = viewport.room(start.rail);
                self.work_fraction = Some(
                    (start.work - delta).clamp(MIN_PANE, viewport.max_work(start.rail)) / room,
                );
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
    fn rail_snap_resists_jitter_and_reverses_without_crossing_the_whole_gap() {
        let view = viewport(1440.);
        let mut prefs = Preferences::default();
        prefs.reconcile(view);
        prefs.begin(Divider::Rail, 260.);
        for (pointer, rail) in [
            (218., 220.),
            (217., 66.),
            (219., 66.),
            (201., 66.),
            (208., 66.),
            (209., 220.),
            (207., 220.),
            (200., 66.),
            (64., 66.),
            (72., 220.),
            (64., 66.),
            (218., 220.),
            (217., 66.),
        ] {
            prefs.drag_to(pointer);
            let layout = prefs.layout(view);
            assert_eq!(
                (layout.rail, layout.work),
                (rail, 640.),
                "pointer {pointer}"
            );
        }
        prefs.end();
        prefs.reconcile(viewport(700.));
        prefs.reconcile(view);
        assert_eq!(prefs.layout(view).rail, 66.);
        prefs.begin(Divider::Rail, 64.);
        prefs.drag_to(72.);
        assert_eq!(prefs.layout(view).rail, 220.);
    }

    #[test]
    fn snapped_rail_respects_native_insets_and_can_reopen_after_the_widest_work_drag() {
        let view = Viewport {
            native_inset: 115.,
            ..viewport(1100.)
        };
        let mut prefs = Preferences::default();
        prefs.reconcile(view);
        prefs.begin(Divider::Rail, 260.);
        prefs.drag_to(110.);
        prefs.end();
        assert_eq!(prefs.layout(view).rail, 115.);
        prefs.begin(Divider::Work, 600.);
        prefs.drag_to(0.);
        prefs.end();
        let held = prefs.layout(view);
        assert_eq!(held.agent, 425.);
        prefs.begin(Divider::Rail, 113.);
        prefs.drag_to(125.);
        prefs.end();
        let reopened = prefs.layout(view);
        assert_eq!(
            (reopened.rail, reopened.agent, reopened.work),
            (220., 320., held.work)
        );
    }

    #[test]
    fn either_drag_order_preserves_the_other_edge_and_restores_both_after_stacking() {
        let mut prefs = Preferences::default();
        let wide = viewport(1440.);
        prefs.reconcile(wide);
        for (edge, delta, rail, work) in [
            (Divider::Rail, -42., 220., 640.),
            (Divider::Work, 200., 220., 440.),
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
