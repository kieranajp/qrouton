//! Which sessions are owed a sound, and which have had theirs.

use super::sound::{Sound, live};
use crate::{session::Rpc, window::Workbench};
use gpui::{Context, Task, Window};
use qrouton_rpc::v1;
use std::{collections::HashMap, time::Duration};

/// The daemon asks for a sound before it sends the state behind it, which can be 2 seconds later.
const PATIENCE: Duration = Duration::from_secs(3);

/// Sessions by root.
#[derive(Default)]
pub(crate) struct Chimes(HashMap<Vec<u8>, Chime>);

#[derive(Default)]
struct Chime {
    /// Runs out when the state never comes.
    owed: Option<Task<()>>,
    /// Already played for the state the session is still in.
    sounded: Option<Sound>,
}

impl Chimes {
    fn ask(&mut self, root: Vec<u8>, patience: Task<()>) {
        self.0.entry(root).or_default().owed = Some(patience);
    }

    fn give_up(&mut self, root: &[u8]) {
        if let Some(chime) = self.0.get_mut(root) {
            chime.owed = None;
        }
    }

    /// The sounds to play now. The session on screen loses its sound.
    fn due(&mut self, chrome: &v1::ChromeFields, on_screen: Option<&[u8]>) -> Vec<Sound> {
        let mut due = Vec::new();
        self.0.retain(|root, chime| {
            let wanted = Sound::wanted(chrome, root);
            if wanted.is_none() || wanted != chime.sounded {
                chime.sounded = None;
                if let Some(sound) = wanted
                    && chime.owed.take().is_some()
                {
                    chime.sounded = wanted;
                    if on_screen != Some(root) {
                        due.push(sound);
                    }
                }
            }
            if live(chrome, root).is_none() {
                chime.owed = None;
            }
            chime.owed.is_some() || chime.sounded.is_some()
        });
        due
    }
}

impl Workbench {
    pub(super) fn chime(&mut self, root: Vec<u8>, window: &Window, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(PATIENCE);
        let asked = root.clone();
        let patience = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, _| this.chimes.give_up(&asked));
        });
        self.chimes.ask(root, patience);
        self.sound_chimes(window);
    }

    pub(crate) fn sound_chimes(&mut self, window: &Window) {
        let Some(rpc) = self.view.rpc.clone().filter(|rpc| rpc.active()) else {
            return;
        };
        let on_screen = self.on_screen(window).map(<[u8]>::to_vec);
        for sound in self.chimes.due(&self.view.chrome, on_screen.as_deref()) {
            self.play(sound, &rpc);
        }
    }

    #[cfg(not(test))]
    fn play(&self, sound: Sound, rpc: &Rpc) {
        rpc.runtime.spawn(async move {
            let _ = super::quiet(&mut sound.player()).status().await;
        });
    }

    #[cfg(test)]
    fn play(&mut self, sound: Sound, _: &Rpc) {
        self.sounds.push(sound);
    }

    /// The session the user is looking at.
    fn on_screen(&self, window: &Window) -> Option<&[u8]> {
        window
            .is_window_active()
            .then_some(self.view.chrome.root.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Mode, State, View, channels};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use qrouton_rpc::v1::{capability_request::Call, event::Payload};
    use std::sync::Arc;
    use tokio::sync::watch;

    const NONE: [Sound; 0] = [];

    struct Desk<'a> {
        root: Entity<Workbench>,
        views: watch::Sender<Arc<View>>,
        cx: &'a mut VisualTestContext,
        runtime: tokio::runtime::Runtime,
    }

    impl<'a> Desk<'a> {
        /// "eel" is on screen in the active window, and "otter" is working.
        fn new(cx: &'a mut TestAppContext) -> Self {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let mut view = View {
                status: State::Connected,
                rpc: Some(Rpc::unreachable(&runtime)),
                ..Default::default()
            };
            view.chrome.sessions = ["eel", "otter"]
                .map(|slug| v1::SessionRow {
                    slug: slug.into(),
                    summary: Some(v1::AgentSummary {
                        running: true,
                        state: "working".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                })
                .to_vec();
            let (views, updates) = watch::channel(Arc::new(view));
            let (commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
            let (root, cx) =
                cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
            cx.update(|window, _| window.activate_window());
            let mut desk = Self {
                root,
                views,
                cx,
                runtime,
            };
            desk.show("eel");
            desk
        }

        fn change(&mut self, change: impl FnOnce(&mut View)) {
            self.views.send_modify(|view| change(Arc::make_mut(view)));
            self.cx.run_until_parked();
        }

        fn show(&mut self, slug: &str) {
            self.change(|view| {
                view.chrome.slug = slug.into();
                view.chrome.root = format!("/sessions/{slug}");
            });
        }

        fn otter(&mut self, state: &str, running: bool) {
            self.change(|view| {
                let summary = view.chrome.sessions[1].summary.as_mut().unwrap();
                (summary.state, summary.running) = (state.into(), running);
            });
        }

        fn ask(&mut self) {
            let chime = Payload::CapabilityRequest(v1::CapabilityRequest {
                id: 0,
                call: Some(Call::Chime(v1::ChimeCall {
                    session_root: b"/sessions/otter".to_vec(),
                })),
            });
            self.cx.update(|window, cx| {
                self.root
                    .update(cx, |w, cx| w.desktop_event(chime, window, cx))
            });
            self.cx.run_until_parked();
        }

        fn wait(&mut self, time: Duration) {
            self.cx.executor().advance_clock(time);
            self.cx.run_until_parked();
        }

        /// The sounds played since the last look.
        fn heard(&mut self) -> Vec<Sound> {
            self.root.update(self.cx, |w, _| w.sounds.split_off(0))
        }
    }

    // Catches choosing the sound from the state the daemon has yet to replace.
    #[gpui::test]
    fn a_state_that_arrives_after_the_chime_chooses_the_sound(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx);
        for (state, sound) in [
            ("your_turn", Sound::Finished),
            ("needs_you", Sound::NeedsYou),
        ] {
            desk.ask();
            // The daemon can take 2 seconds, and the update needs time to arrive.
            desk.wait(Duration::from_millis(2500));
            assert_eq!(desk.heard(), NONE);
            desk.otter(state, true);
            assert_eq!(desk.heard(), [sound]);
            desk.otter("working", true);
        }
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), NONE, "a turn nobody chimed for");
        desk.ask();
        assert_eq!(desk.heard(), [Sound::Finished], "the state came first");
    }

    // Catches a chime left waiting for a later turn.
    #[gpui::test]
    fn a_state_that_never_arrives_plays_nothing(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx);
        desk.ask();
        desk.wait(PATIENCE);
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), NONE);
    }

    // Catches a sound for a session the user opened before its state arrived.
    #[gpui::test]
    fn opening_the_session_during_the_wait_keeps_it_quiet(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx);
        desk.ask();
        desk.show("otter");
        desk.otter("your_turn", true);
        desk.show("eel");
        assert_eq!(desk.heard(), NONE);
        desk.otter("working", true);
        desk.ask();
        desk.show("otter");
        desk.cx.deactivate_window();
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), [Sound::Finished], "the window is not in use");
        desk.cx.update(|window, _| window.activate_window());
        desk.otter("working", true);
        desk.ask();
        desk.show("eel");
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), [Sound::Finished], "left before it finished");
    }

    // Catches a second sound for one turn, and a stale state sounding for the next.
    #[gpui::test]
    fn a_turn_sounds_once_however_often_it_chimes(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx);
        desk.ask();
        desk.ask();
        desk.otter("needs_you", true);
        assert_eq!(desk.heard(), [Sound::NeedsYou]);
        desk.ask();
        assert_eq!(desk.heard(), NONE);
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), [Sound::Finished]);
    }

    // Catches a sound for an agent that stopped before its state arrived.
    #[gpui::test]
    fn a_session_that_stops_during_the_wait_stays_quiet(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx);
        desk.ask();
        desk.otter("working", false);
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), NONE);
        desk.otter("working", true);
        desk.ask();
        let mut gone = None;
        desk.change(|view| gone = view.chrome.sessions.pop());
        desk.change(|view| view.chrome.sessions.extend(gone));
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), NONE);
    }

    // Catches a dropped connection losing the only chime, or sounding it twice.
    #[gpui::test]
    fn a_reconnect_during_the_wait_sounds_once(cx: &mut TestAppContext) {
        let mut desk = Desk::new(cx);
        desk.ask();
        let rpc = Rpc::unreachable(&desk.runtime);
        desk.change(|view| {
            view.rpc = None;
            view.status = State::Error("closed".into());
        });
        desk.otter("your_turn", true);
        assert_eq!(desk.heard(), NONE);
        desk.change(|view| {
            view.epoch += 1;
            view.rpc = Some(rpc);
            view.status = State::Connected;
        });
        assert_eq!(desk.heard(), [Sound::Finished]);
        desk.ask();
        assert_eq!(desk.heard(), NONE);
    }
}
