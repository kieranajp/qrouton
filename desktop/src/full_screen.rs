use crate::window::{Keyboard, Workbench};
use gpui::{Context, Task, Window};
use std::time::{Duration, Instant};

/// How long the desktop has to answer before a toggle counts as ignored.
const PATIENCE: Duration = Duration::from_secs(2);
/// macOS ignores a toggle while the last change is still animating.
const REST: Duration = Duration::from_millis(if cfg!(target_os = "macos") { 1000 } else { 0 });

/// Something that fills the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Viewer {
    Gallery,
    Slides,
}

struct Sent {
    at: Instant,
    /// The state the toggle brings.
    to: bool,
}

/// Asks the desktop for full screen. GPUI can only toggle, and the answer comes late or never.
#[derive(Default)]
pub(crate) struct FullScreen {
    /// What fills the window, and the keyboard to give back after it.
    viewer: Option<(Viewer, Keyboard)>,
    /// Whether leaving the viewer also leaves full screen.
    restore: bool,
    wanted: Option<bool>,
    /// The toggle that has had no answer yet.
    sent: Option<Sent>,
    landed: Option<Instant>,
    wake: Option<Task<()>>,
}

impl FullScreen {
    pub fn shows(&self, viewer: Viewer) -> bool {
        self.viewer.as_ref().is_some_and(|(v, _)| *v == viewer)
    }

    /// Gives up on a toggle that was ignored, so that another may be sent.
    fn forget_ignored(&mut self, now: Instant) {
        if (self.sent.as_ref()).is_some_and(|sent| now - sent.at >= PATIENCE) {
            self.sent = None;
            self.wanted = None;
        }
    }

    /// The state the window is on its way to.
    fn heading(&self, real: bool) -> bool {
        let sent = self.sent.as_ref().map(|sent| sent.to);
        self.wanted.or(sent).unwrap_or(real)
    }

    fn enter(&mut self, viewer: Viewer, keyboard: Keyboard, real: bool, now: Instant) {
        let owed = self.wanted == Some(false);
        self.forget_ignored(now);
        self.restore = owed || !self.heading(real);
        self.viewer = Some((viewer, keyboard));
        self.wanted = Some(true);
    }

    /// Returns the keyboard to give back. An entry still on its way is undone when it lands.
    pub fn leave(&mut self) -> Option<Keyboard> {
        let (_, keyboard) = self.viewer.take()?;
        self.wanted = std::mem::take(&mut self.restore).then_some(false);
        Some(keyboard)
    }

    /// The person's own command, which replaces whatever a viewer wanted.
    fn toggle(&mut self, real: bool, now: Instant) {
        self.forget_ignored(now);
        self.wanted = Some(!self.heading(real));
        self.restore = false;
    }

    /// Compares the real state with the wanted one. Returns whether to toggle now.
    fn settle(&mut self, real: bool, now: Instant, rest: Duration) -> bool {
        if self.sent.as_ref().is_some_and(|sent| sent.to == real) {
            self.sent = None;
            self.landed = Some(now);
        }
        // A second toggle could undo the first.
        if self.sent.is_some() {
            return false;
        }
        if self.wanted == Some(real) {
            self.wanted = None;
        }
        let Some(to) = self.wanted.filter(|_| self.resting(now, rest).is_none()) else {
            return false;
        };
        self.sent = Some(Sent { at: now, to });
        true
    }

    /// How long until the last change has finished.
    fn resting(&self, now: Instant, rest: Duration) -> Option<Duration> {
        let left = rest.checked_sub(now - self.landed?)?;
        (!left.is_zero()).then_some(left)
    }
}

impl Workbench {
    /// Fills the window with a viewer at once, whether or not the desktop follows.
    pub(crate) fn enter_viewer(
        &mut self,
        viewer: Viewer,
        keyboard: Keyboard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        let previous = std::mem::replace(&mut self.keyboard, keyboard);
        let screen = &mut self.full_screen;
        screen.enter(viewer, previous, window.is_fullscreen(), now);
        if !window.window_controls().fullscreen {
            screen.wanted = None;
            screen.restore = false;
        }
        self.settle_full_screen(window, cx);
    }

    pub(crate) fn close_viewer(&mut self) {
        if let Some(keyboard) = self.full_screen.leave() {
            self.keyboard = keyboard;
        }
    }

    pub(crate) fn toggle_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.full_screen.toggle(window.is_fullscreen(), now);
        self.settle_full_screen(window, cx);
    }

    pub(crate) fn settle_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let screen = &mut self.full_screen;
        if screen.settle(window.is_fullscreen(), now, REST) {
            window.toggle_fullscreen();
        } else if screen.wanted.is_some()
            && let Some(left) = screen.resting(now, REST)
        {
            screen.wake = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(left).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desktop that answers a toggle only when told to.
    struct Desktop {
        screen: FullScreen,
        real: bool,
        now: Instant,
        toggles: usize,
        rest: Duration,
    }

    impl Desktop {
        fn new(real: bool) -> Self {
            Self {
                screen: Default::default(),
                real,
                now: Instant::now(),
                toggles: 0,
                rest: Duration::ZERO,
            }
        }
        fn settle(&mut self) {
            if self.screen.settle(self.real, self.now, self.rest) {
                self.toggles += 1;
            }
        }
        fn enter(&mut self) {
            let (real, now) = (self.real, self.now);
            self.screen
                .enter(Viewer::Gallery, Keyboard::None, real, now);
            self.settle();
        }
        fn leave(&mut self) {
            self.screen.leave();
            self.settle();
        }
        fn command(&mut self) {
            self.screen.toggle(self.real, self.now);
            self.settle();
        }
        fn land(&mut self) {
            assert!(self.toggles > 0, "nothing was asked for");
            self.toggles -= 1;
            self.real = !self.real;
            self.settle();
        }
        fn wait(&mut self, seconds: u64) {
            self.now += Duration::from_secs(seconds);
            self.settle();
        }
        /// The real state once every toggle has landed.
        fn rests(&mut self) -> bool {
            for _ in 0..10 {
                if self.toggles == 0 {
                    return self.real;
                }
                self.land();
            }
            panic!("the window never settles");
        }
    }

    // The window would be stranded in full screen, or toggled back into it.
    #[test]
    fn leaving_before_the_entry_lands_undoes_it_when_it_does() {
        let mut d = Desktop::new(false);
        d.enter();
        d.leave();
        assert_eq!(d.toggles, 1, "a second toggle could cancel the first");
        d.land();
        assert!(d.real);
        assert_eq!(d.toggles, 1);
        assert!(!d.rests());
    }

    #[test]
    fn an_entry_that_lands_long_after_leaving_is_still_undone_once() {
        let mut d = Desktop::new(false);
        d.enter();
        d.leave();
        d.wait(30);
        assert_eq!(d.toggles, 1);
        assert!(!d.rests());
        d.wait(30);
        assert_eq!(d.toggles, 0);
    }

    #[test]
    fn a_refused_entry_is_asked_for_again_only_by_a_new_one() {
        let mut d = Desktop::new(false);
        d.enter();
        d.toggles = 0;
        d.wait(3);
        d.leave();
        assert_eq!(
            d.toggles, 0,
            "leaving must not put the window into full screen"
        );
        d.enter();
        assert_eq!(d.toggles, 1);
        d.land();
        d.leave();
        assert!(!d.rests());
    }

    #[test]
    fn a_window_already_in_full_screen_stays_there() {
        let mut d = Desktop::new(true);
        d.enter();
        d.leave();
        assert_eq!(d.toggles, 0);
        assert!(d.real);
    }

    #[test]
    fn entering_again_while_leaving_still_restores_the_window_afterwards() {
        let mut d = Desktop::new(false);
        d.enter();
        d.land();
        d.leave();
        d.enter();
        assert!(d.rests());
        d.leave();
        assert!(!d.rests());
    }

    // The window would stay in full screen for good.
    #[test]
    fn an_ignored_exit_is_still_owed_after_another_viewer() {
        let mut d = Desktop::new(false);
        d.enter();
        d.land();
        d.leave();
        d.toggles = 0;
        d.wait(3);
        d.enter();
        d.leave();
        assert!(!d.rests());
    }

    #[test]
    fn a_window_taken_out_of_full_screen_during_a_viewer_is_left_alone() {
        let mut d = Desktop::new(false);
        d.enter();
        d.land();
        d.real = false;
        d.settle();
        d.leave();
        assert_eq!(d.toggles, 0);
        assert!(!d.real);
    }

    #[test]
    fn the_persons_own_command_wins_at_every_point() {
        // After leaving, while the entry is on its way.
        let mut d = Desktop::new(false);
        d.enter();
        d.leave();
        d.command();
        assert!(d.rests());

        // While the viewer's entry is on its way.
        let mut d = Desktop::new(false);
        d.enter();
        d.command();
        assert!(!d.rests());
        d.leave();
        assert!(!d.rests());

        // After a refusal.
        let mut d = Desktop::new(false);
        d.enter();
        d.leave();
        d.toggles = 0;
        d.wait(3);
        d.command();
        assert!(d.rests());

        // When full screen was already the person's choice.
        let mut d = Desktop::new(true);
        d.enter();
        d.command();
        assert!(!d.rests());
        d.leave();
        assert!(!d.rests());

        // Before it lands, a viewer opened over it does not undo it.
        let mut d = Desktop::new(false);
        d.command();
        d.enter();
        d.leave();
        assert!(d.rests());
    }

    // macOS drops a toggle sent while it animates, and leaving would never be answered.
    #[test]
    fn a_toggle_waits_for_the_last_change_to_finish() {
        let mut d = Desktop::new(false);
        d.rest = Duration::from_secs(1);
        d.enter();
        d.land();
        d.leave();
        assert_eq!(d.toggles, 0);
        d.wait(1);
        assert_eq!(d.toggles, 1);
        d.land();
        assert!(!d.real);
    }
}
