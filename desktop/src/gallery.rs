mod changes;
pub(crate) mod files;
pub(crate) mod media;
mod viewer;

use crate::{
    commands::Intent,
    pane::{Controls, Draws, Event, Sink, redraw, sink},
    session::{Rpc, State, View},
    ui::{self, Control},
    viewer::Bar,
};
use gpui::{App, Context, EventEmitter};
use qrouton_rpc::v1;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::task::AbortHandle;

const REFUSED: &str = "Couldn’t change the gallery selection.";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Op {
    Step(i32),
    Choose(i32),
    All(bool),
    Full,
    Leave,
    // Each of these acts on the file at that place.
    Copy(i32),
    Path(i32),
    Reveal(i32),
    Play(i32),
}

/// What a file's menu offers. A file on another machine has only a path to give.
pub(crate) fn menu(index: i32, here: bool) -> impl Iterator<Item = (&'static str, Op)> {
    [
        ("Copy", Op::Copy(index)),
        ("Copy path", Op::Path(index)),
        ("Show file", Op::Reveal(index)),
    ]
    .into_iter()
    .filter(move |(_, op)| here || matches!(op, Op::Path(_)))
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Inputs {
    pub controls: Controls,
    pub width: f32,
    pub full: bool,
    /// The file whose menu is open.
    pub menu: Option<i32>,
}

/// The part of the snapshot the gallery draws.
#[derive(Clone, Default, PartialEq)]
struct Shown {
    doc: Option<Arc<v1::Document>>,
    error: Option<String>,
}

#[derive(Default)]
pub(crate) struct Gallery {
    inputs: Inputs,
    shown: Shown,
    rpc: Option<Rpc>,
    draws: Draws,
    index: i32,
    all: bool,
    bar: Bar,
    pending: Option<u64>,
    generation: u64,
    grid: gpui::UniformListScrollHandle,
    reveal: bool,
    images: HashMap<(i32, bool), media::Loaded>,
    jobs: HashMap<(i32, bool), AbortHandle>,
    changes: HashMap<(i32, bool), changes::Change>,
    /// Looks for overwritten files while a gallery is shown.
    watch: Option<gpui::Task<()>>,
    operation: Option<files::Operation>,
    error: Option<&'static str>,
    copied: Option<(Op, gpui::Task<()>)>,
}

impl EventEmitter<Event> for Gallery {}

impl View {
    pub(crate) fn gallery_tab(&self) -> bool {
        self.selected_tab().is_some_and(|id| {
            self.documents.get(id).map_or_else(
                || {
                    self.surfaces
                        .tabs
                        .iter()
                        .any(|t| t.id == id && t.format == "assets")
                },
                |d| d.format == "assets",
            )
        })
    }
    pub(crate) fn gallery_doc(&self) -> Option<&Arc<v1::Document>> {
        let doc = self.documents.get(self.selected_tab()?)?;
        media::token(doc)?;
        Some(doc)
    }
}

impl Gallery {
    pub(crate) fn new(draws: Draws, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.release(cx)).detach();
        Self {
            inputs: Inputs {
                controls: Controls {
                    sink: sink(cx),
                    ..Default::default()
                },
                ..Default::default()
            },
            draws,
            ..Default::default()
        }
    }
    pub(crate) fn sink(&self) -> Sink {
        self.inputs.controls.sink.clone()
    }
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
    pub(crate) fn index(&self) -> i32 {
        self.index
    }
    /// `drawing` says the window is mid-draw, when GPUI ignores a notify.
    pub(crate) fn accept(&mut self, next: Inputs, drawing: bool, cx: &mut Context<Self>) {
        if self.inputs == next {
            return;
        }
        let previous = std::mem::replace(&mut self.inputs, next);
        if !self.inputs.full {
            self.bar = Bar::default();
        }
        let resized = Inputs {
            width: self.inputs.width,
            ..previous
        };
        redraw(drawing, self.inputs == resized, cx);
    }
    fn release(&mut self, cx: &mut App) {
        self.operation = None;
        self.prune(|_| false, cx);
    }
    fn prune(&mut self, keep: impl Fn((i32, bool)) -> bool, cx: &mut App) {
        self.jobs.retain(|&key, job| {
            if keep(key) {
                true
            } else {
                job.abort();
                false
            }
        });
        self.changes.retain(|&key, _| keep(key));
        self.images.retain(|&key, item| {
            if keep(key) {
                return true;
            }
            if let Ok(Some(image)) = &item.content {
                cx.drop_image(image.clone(), None);
            }
            false
        });
    }
    fn select(&mut self, index: i32, cx: &mut Context<Self>) {
        self.generation += 1;
        self.operation = None;
        self.copied = None;
        self.error = None;
        self.reveal = true;
        self.index = index;
        let all = self.all;
        self.prune(|(i, thumb)| if thumb { all } else { i == index }, cx);
        cx.notify();
    }
    /// Fills a picture and its small copy, which no daemon is there to send.
    #[cfg(test)]
    pub(crate) fn sample(&mut self, index: i32, picture: image::RgbaImage) {
        for thumb in [false, true] {
            let frame = image::Frame::new(picture.clone());
            let content = Ok(Some(Arc::new(gpui::RenderImage::new([frame]))));
            let version = vec![1];
            self.images
                .insert((index, thumb), media::Loaded { version, content });
        }
    }
    fn current(&self) -> Option<&media::Loaded> {
        self.images.get(&(self.index, false))
    }

    /// Returns whether a different gallery, or none, replaced this one.
    pub(crate) fn reconcile(&mut self, old: &View, next: &View, cx: &mut Context<Self>) -> bool {
        // A cached gallery would not otherwise retry the images it had no connection for.
        if self.rpc.is_some() != next.rpc.is_some() {
            cx.notify();
        }
        self.rpc.clone_from(&next.rpc);
        let before = old.gallery_doc();
        let doc = next
            .gallery_doc()
            .filter(|_| matches!(next.status, State::Connected));
        let shown = Shown {
            doc: doc.cloned(),
            error: next
                .selected_tab()
                .and_then(|id| next.document_errors.get(id))
                .cloned(),
        };
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
        if before.is_none() && doc.is_none() {
            return false;
        }
        let same = old.epoch == next.epoch
            && old.instance == next.instance
            && old.chrome.slug == next.chrome.slug
            && old.selection == next.selection
            && old.selected_tab() == next.selected_tab()
            && before
                .zip(doc)
                .is_some_and(|(a, b)| a.assets[0].url == b.assets[0].url);
        if !same {
            self.release(cx);
            *self = Self {
                inputs: self.inputs.clone(),
                shown: self.shown.clone(),
                rpc: self.rpc.clone(),
                draws: self.draws.clone(),
                generation: self.generation + 1,
                ..Default::default()
            };
            cx.notify();
        }
        if let Some(doc) = doc {
            if self.watch.is_none() {
                self.watch = Some(Self::watch(cx));
            }
            let mut failed = false;
            if let Some((request, ok)) = next.gallery_reply
                && self.pending == Some(request)
            {
                self.pending = None;
                failed = !ok;
                cx.notify();
            }
            if self.pending.is_none()
                && (self.index != doc.current_index
                    || before.is_some_and(|old| old.revision != doc.revision))
            {
                self.select(doc.current_index, cx);
            }
            if failed {
                self.error = Some(REFUSED)
            }
        }
        !same
    }

    fn fetch_image(&mut self, index: i32, thumb: bool, cx: &mut Context<Self>) {
        let slot = (index, thumb);
        if !self.images.contains_key(&slot) {
            self.load(slot, cx);
        }
    }

    fn load(&mut self, slot: (i32, bool), cx: &mut Context<Self>) {
        if self.jobs.contains_key(&slot) {
            return;
        }
        let (index, thumb) = slot;
        let Some(doc) = &self.shown.doc else {
            return;
        };
        let Some(rpc) = &self.rpc else {
            return;
        };
        let item = doc.assets[index as usize - 1].clone();
        let asset = media::reference(media::token(doc).unwrap(), index);
        let replaces = self.holds(slot);
        let id = std::rc::Rc::new(std::cell::OnceCell::new());
        let job = rpc.dispatch(
            cx,
            move |rpc| media::load(rpc, asset, item, thumb, replaces),
            {
                let id = id.clone();
                move |this, result, cx| {
                    if this.jobs.get(&slot).map(|h| h.id()).as_ref() != id.get() {
                        return;
                    }
                    this.jobs.remove(&slot);
                    this.receive(slot, result.ok(), cx);
                }
            },
        );
        id.set(job.id()).unwrap();
        self.jobs.insert(slot, job);
    }

    /// The caller supplies the document and full-screen state, because a press must be judged
    /// against the window's live values and a drawing against the pushed ones.
    pub(crate) fn enabled(
        &self,
        doc: Option<&v1::Document>,
        full: bool,
        stamp: u64,
        op: Op,
    ) -> bool {
        let Some(doc) = doc.filter(|_| self.generation == stamp && self.index > 0) else {
            return false;
        };
        let count = doc.assets.len() as i32;
        use Op::*;
        match op {
            Step(n) => (1..=count).contains(&(self.index + n)),
            Choose(i) => self.all && (1..=count).contains(&i),
            Full => {
                !full
                    && self
                        .current()
                        .is_some_and(|a| matches!(a.content, Ok(Some(_))))
            }
            Leave => full,
            All(_) => !full,
            Copy(i) | Path(i) | Reveal(i) | Play(i) => {
                (1..=count).contains(&i) && self.file_enabled(&doc.assets[i as usize - 1], i, op)
            }
        }
    }
    fn bind(&self, control: Control, op: Op) -> ui::Action {
        let doc = self.shown.doc.as_deref();
        self.inputs.controls.bind(
            control,
            Intent::Gallery(self.generation, op),
            self.enabled(doc, self.inputs.full, self.generation, op),
        )
    }

    /// `send` queues a selection by index, gallery token and request, and reports whether it fitted.
    pub(crate) fn act(
        &mut self,
        op: Op,
        root: &str,
        slug: &str,
        send: impl FnOnce(i32, String, u64) -> bool,
        cx: &mut Context<Self>,
    ) {
        match op {
            Op::Full => self.wake(cx),
            Op::Leave => (),
            Op::All(all) => {
                self.all = all;
                if !all {
                    self.prune(|(_, thumb)| !thumb, cx);
                }
                self.reveal = true;
            }
            Op::Step(_) | Op::Choose(_) => {
                let index = match op {
                    Op::Step(delta) => self.index + delta,
                    Op::Choose(i) => {
                        self.all = false;
                        self.prune(|(_, thumb)| !thumb, cx);
                        i
                    }
                    _ => unreachable!(),
                };
                if index != self.index {
                    let doc = self.shown.doc.as_ref().unwrap();
                    let token = media::token(doc).unwrap().to_owned();
                    if send(index, token, self.generation + 1) {
                        self.select(index, cx);
                        self.pending = Some(self.generation);
                    } else {
                        self.error = Some(REFUSED)
                    }
                }
            }
            Op::Copy(index) | Op::Path(index) | Op::Reveal(index) | Op::Play(index) => {
                self.file(index, op, root, slug, cx)
            }
        }
        cx.notify();
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        self.bar.wake(|this| Some(&mut this.bar), cx);
    }
}

#[gpui::test]
fn gallery_fullscreen_wakes_on_motion_preserves_rapid_steps_and_discards_closed_jobs(
    cx: &mut gpui::TestAppContext,
) {
    use crate::{
        full_screen::Viewer,
        session::{Mode, channels},
        window::{Keyboard, Workbench},
    };
    use gpui::{point, px};
    use std::path::PathBuf;
    let (commands, _, _task) = channels(PathBuf::new().into(), Mode::Fixture);
    let mut view = View {
        status: State::Connected,
        ..Default::default()
    };
    view.chrome.slug = "first".into();
    view.surfaces.tabs.push(v1::Tab {
        id: "photos".into(),
        kind: "document".into(),
        format: "assets".into(),
        ..Default::default()
    });
    view.documents.insert(
        "photos".into(),
        v1::Document {
            format: "assets".into(),
            current_index: 1,
            revision: 1,
            assets: (1..=3)
                .map(|i| v1::DocumentAsset {
                    url: format!("/gallery/key/{i}"),
                    source: format!("{i}.png"),
                    kind: "image".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
        .into(),
    );
    let (sender, updates) = tokio::sync::watch::channel(Arc::new(view));
    let (root, cx) = cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    let gallery = root.read_with(cx, |w, _| w.gallery.clone());
    gallery.update(cx, |this, cx| {
        let frame = image::Frame::new(image::RgbaImage::new(8, 4));
        this.images.insert(
            (1, false),
            media::Loaded {
                version: vec![1],
                content: Ok(Some(Arc::new(gpui::RenderImage::new([frame])))),
            },
        );
        cx.notify();
    });
    let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
    draw(cx);
    let picture = cx.debug_bounds("gallery-image").unwrap().center();
    cx.simulate_click(picture, Default::default());
    draw(cx);
    assert!(cx.debug_bounds("gallery-bar").is_some());
    cx.executor().advance_clock(Duration::from_millis(2501));
    cx.run_until_parked();
    draw(cx);
    assert!(cx.debug_bounds("gallery-bar").is_none());
    cx.simulate_keystrokes("right right right");
    assert_eq!(gallery.read_with(cx, |g, _| g.index), 3);
    let pending = gallery.read_with(cx, |g, _| g.pending.unwrap());
    sender.send_modify(|v| Arc::make_mut(v).gallery_reply = Some((pending - 1, false)));
    cx.run_until_parked();
    assert_eq!(gallery.read_with(cx, |g, _| g.index), 3);
    cx.simulate_mouse_move(point(px(300.), px(270.)), None, Default::default());
    draw(cx);
    assert!(cx.debug_bounds("gallery-bar").is_some());
    cx.simulate_keystrokes("escape");
    assert!(
        !root.read_with(cx, |w, _| w.full_screen.shows(Viewer::Gallery)
            || w.keyboard == Keyboard::Gallery)
    );
    sender.send_modify(|v| Arc::make_mut(v).gallery_reply = Some((pending, false)));
    cx.run_until_parked();
    assert_eq!(gallery.read_with(cx, |g, _| g.index), 1);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let job = runtime.spawn(std::future::pending::<()>());
    gallery.update(cx, |g, _| {
        g.jobs.insert((1, false), job.abort_handle());
    });
    sender.send_modify(|v| Arc::make_mut(v).surfaces.tabs.clear());
    cx.run_until_parked();
    runtime.block_on(tokio::task::yield_now());
    assert!(job.is_finished());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Popup,
        full_screen::Viewer,
        session::{ChoiceResult, Mode, channels},
        terminal::{Size, Terminal},
        window::{DrawCounts, Workbench},
    };
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use std::path::PathBuf;
    use tokio::sync::watch;

    pub(super) struct Fixture {
        pub root: Entity<Workbench>,
        pub gallery: Entity<Gallery>,
        views: watch::Sender<Arc<View>>,
        provider: Terminal,
    }

    impl Fixture {
        pub fn open(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
            let (commands, _, _) = channels(PathBuf::new().into(), Mode::Fixture);
            let provider = Terminal::new("provider".into(), "one".into(), Size::default());
            let mut view = View {
                status: State::Connected,
                active: "provider".into(),
                panes: vec![provider.pane.clone()],
                ..Default::default()
            };
            view.chrome.slug = "first".into();
            view.chrome.terminal = "provider".into();
            view.chrome.sessions.push(v1::SessionRow {
                slug: "second".into(),
                ..Default::default()
            });
            view.chrome.documents.push(Default::default());
            view.surfaces.tabs.push(v1::Tab {
                id: "photos".into(),
                kind: "document".into(),
                format: "assets".into(),
                ..Default::default()
            });
            let asset = |i| v1::DocumentAsset {
                url: format!("/gallery/key/{i}"),
                source: format!("{i}.png"),
                kind: "image".into(),
                ..Default::default()
            };
            let photos = v1::Document {
                format: "assets".into(),
                current_index: 1,
                revision: 1,
                assets: (1..=3).map(asset).collect(),
                ..Default::default()
            };
            view.documents.insert("photos".into(), photos.into());
            let (views, updates) = watch::channel(Arc::new(view));
            let (root, cx) =
                cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
            let gallery = root.read_with(cx, |w, _| w.gallery.clone());
            let mut this = Self {
                root,
                gallery,
                views,
                provider,
            };
            this.output(cx);
            this.output(cx);
            (this, cx)
        }
        pub fn change(&self, cx: &mut VisualTestContext, change: impl FnOnce(&mut View)) {
            self.views.send_modify(|v| change(Arc::make_mut(v)));
            cx.run_until_parked();
        }
        fn output(&mut self, cx: &mut VisualTestContext) {
            self.provider.output(&v1::TerminalOutput {
                terminal_id: "provider".into(),
                lifetime: "one".into(),
                replay: self.provider.next.is_none(),
                offset: self.provider.next.unwrap_or_default(),
                data: b"qrouton".to_vec(),
                ..Default::default()
            });
            let latest = self.views.borrow().clone();
            self.views.send_replace(latest);
            cx.run_until_parked();
        }
        pub fn run(&self, op: Op, cx: &mut VisualTestContext) {
            self.root.update_in(cx, |w, window, cx| {
                let generation = w.gallery.read(cx).generation;
                w.run(Intent::Gallery(generation, op), window, cx)
            });
            cx.run_until_parked();
        }
        fn picture(&self, cx: &mut VisualTestContext) {
            self.gallery.update(cx, |g, _| {
                let frame = image::Frame::new(image::RgbaImage::new(8, 4));
                g.images.insert(
                    (1, false),
                    media::Loaded {
                        version: vec![1],
                        content: Ok(Some(Arc::new(gpui::RenderImage::new([frame])))),
                    },
                );
            });
        }
        pub fn enter_full_screen(&self, cx: &mut VisualTestContext) {
            self.picture(cx);
            self.run(Op::Full, cx);
            assert!(self.gallery.read_with(cx, |g, _| g.inputs.full));
        }
        fn popup(&self, popup: Option<Popup>, cx: &mut VisualTestContext) {
            self.root.update(cx, |w, cx| {
                w.popup = popup;
                cx.notify();
            });
            cx.run_until_parked();
        }
        pub fn draws(&self, cx: &mut VisualTestContext) -> DrawCounts {
            self.root.read_with(cx, |w, _| w.draw_counts())
        }
    }

    #[gpui::test]
    fn terminal_output_draws_the_grid_and_leaves_an_open_gallery_cached(cx: &mut TestAppContext) {
        let (mut f, cx) = Fixture::open(cx);
        for all in [false, true] {
            f.run(Op::All(all), cx);
            let start = f.draws(cx);
            f.output(cx);
            let end = f.draws(cx);
            assert_eq!(end.terminals, start.terminals + 1);
            assert_eq!(end.gallery, start.gallery, "all={all}");
        }
    }

    #[gpui::test]
    fn an_unrelated_snapshot_leaves_a_full_screen_gallery_cached(cx: &mut TestAppContext) {
        let (f, cx) = Fixture::open(cx);
        f.enter_full_screen(cx);
        let start = f.draws(cx);
        f.change(cx, |v| v.chrome.sessions[0].name = "renamed".into());
        let end = f.draws(cx);
        assert_eq!(end.root, start.root + 1);
        assert_eq!(end.gallery, start.gallery);
    }

    // A cached pane would vanish from the accessibility tree on the next frame.
    #[gpui::test]
    fn accessibility_draws_the_gallery_once_for_each_terminal_wake(cx: &mut TestAppContext) {
        let (mut f, cx) = Fixture::open(cx);
        cx.simulate_accessibility_activation();
        f.output(cx);
        for _ in 0..2 {
            let start = f.draws(cx);
            f.output(cx);
            assert_eq!(f.draws(cx).gallery, start.gallery + 1);
        }
    }

    // In full screen a new scale leaves the pane's bounds alone, so only the pushed value redraws it.
    #[gpui::test]
    fn a_popup_and_a_new_scale_each_redraw_the_gallery(cx: &mut TestAppContext) {
        let (f, cx) = Fixture::open(cx);
        let start = f.draws(cx).gallery;
        f.popup(Some(Popup::App), cx);
        assert_eq!(f.draws(cx).gallery, start + 1);
        f.popup(None, cx);
        assert_eq!(f.draws(cx).gallery, start + 2);
        f.enter_full_screen(cx);
        let start = f.draws(cx).gallery;
        f.change(cx, |v| v.ui_scale = Some(150));
        assert_eq!(f.draws(cx).gallery, start + 1);
    }

    #[gpui::test]
    fn a_finished_image_redraws_the_gallery_without_notifying_the_window(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(Rpc::unreachable(&runtime)));
        let slot = (1, false);
        let finished = (0..5000).any(|_| {
            runtime.block_on(async { tokio::time::sleep(Duration::from_millis(1)).await });
            f.gallery.read_with(cx, |g, _| g.jobs[&slot].is_finished())
        });
        assert!(finished);
        let notified = Rc::new(Cell::new(0));
        let count = notified.clone();
        let _observe =
            cx.update(|_, cx| cx.observe(&f.root, move |_, _| count.set(count.get() + 1)));
        let start = f.draws(cx).gallery;
        cx.run_until_parked();
        assert!(f.gallery.read_with(cx, |g, _| g.images.contains_key(&slot)));
        assert_eq!(f.draws(cx).gallery, start + 1);
        assert_eq!(notified.get(), 0);
    }

    // The window closes an emptied menu while drawing, when GPUI ignores a notify.
    #[gpui::test]
    fn a_menu_closed_during_a_draw_leaves_the_gallery_with_live_controls(cx: &mut TestAppContext) {
        let (f, cx) = Fixture::open(cx);
        f.popup(Some(Popup::Docs(None)), cx);
        assert!(!f.gallery.read_with(cx, |g, _| g.inputs.controls.top));
        f.change(cx, |v| v.chrome.documents.clear());
        assert!(f.root.read_with(cx, |w, _| w.popup.is_none()));
        let all = cx.debug_bounds("plain-document").unwrap().center();
        cx.simulate_click(all, Default::default());
        assert!(f.gallery.read_with(cx, |g, _| g.all));
    }

    // Full screen hides the rejection notice, whose height would redraw the gallery anyway.
    #[gpui::test]
    fn a_rejected_session_switch_leaves_the_gallery_with_live_controls(cx: &mut TestAppContext) {
        let (f, cx) = Fixture::open(cx);
        f.enter_full_screen(cx);
        f.root.update(cx, |w, cx| w.choose("second".into(), cx));
        cx.run_until_parked();
        assert!(f.gallery.read_with(cx, |g, _| g.inputs.controls.switching));
        let selection = f.root.read_with(cx, |w, _| w.view.selection);
        f.change(cx, |v| {
            v.selection = selection;
            v.choice = Some(ChoiceResult::Rejected("busy".into()));
        });
        let close = cx.debug_bounds("gallery-close").unwrap().center();
        cx.simulate_click(close, Default::default());
        assert!(
            f.root
                .read_with(cx, |w, _| !w.full_screen.shows(Viewer::Gallery))
        );
    }

    // The late change would leave the window in full screen with nothing to undo it.
    #[gpui::test]
    fn leaving_full_screen_restores_the_window_when_the_native_change_is_late(
        cx: &mut TestAppContext,
    ) {
        let (f, cx) = Fixture::open(cx);
        f.picture(cx);
        let run =
            |w: &mut Workbench, op, window: &mut gpui::Window, cx: &mut Context<Workbench>| {
                let generation = w.gallery.read(cx).generation;
                w.run(Intent::Gallery(generation, op), window, cx)
            };
        f.root.update_in(cx, |w, window, cx| {
            run(w, Op::Full, window, cx);
            assert!(window.is_fullscreen());
            // The test window answers at once, so this takes the answer back.
            window.toggle_fullscreen();
            run(w, Op::Leave, window, cx);
            assert!(!window.is_fullscreen());
        });
        cx.run_until_parked();
        assert!(!cx.update(|window, _| window.is_fullscreen()));
        cx.update(|window, _| window.toggle_fullscreen());
        cx.run_until_parked();
        assert!(!cx.update(|window, _| window.is_fullscreen()));
    }

    #[gpui::test]
    fn leaving_a_focused_gallery_keeps_keys_from_the_terminal_until_the_tab_changes(
        cx: &mut TestAppContext,
    ) {
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| {
            v.surfaces.tabs.push(v1::Tab {
                id: "notes".into(),
                kind: "document".into(),
                ..Default::default()
            })
        });
        f.run(Op::All(true), cx);
        f.root.update_in(cx, |w, window, cx| {
            w.run(Intent::Select("notes".into()), window, cx)
        });
        assert!(!f.root.read_with(cx, |w, _| w.typing("provider")));
        f.change(cx, |v| v.surfaces.selected = "notes".into());
        assert!(f.root.read_with(cx, |w, _| w.typing("provider")));
    }

    #[gpui::test]
    fn a_press_delivered_after_the_selection_changed_does_nothing(cx: &mut TestAppContext) {
        let (f, cx) = Fixture::open(cx);
        for (changed, all) in [(1, false), (0, true)] {
            cx.update(|_, cx| {
                f.gallery.update(cx, |g, cx| {
                    cx.emit(Event::Press {
                        stamp: g.inputs.controls.stamp.clone(),
                        editor: None,
                        intent: Intent::Gallery(g.generation, Op::All(true)),
                        keyboard: false,
                    })
                });
                f.root.update(cx, |w, _| w.view.selection += changed);
            });
            assert_eq!(f.gallery.read_with(cx, |g, _| g.all), all);
            f.root.update(cx, |w, _| w.view.selection -= changed);
        }
    }

    // Catches Copy giving a newer picture than the thumbnail on screen, after the full one loaded.
    #[gpui::test]
    fn copy_in_the_grid_takes_the_version_its_thumbnail_shows(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(Rpc::unreachable(&runtime)));
        f.run(Op::All(true), cx);
        for (whole, all, full, version, small) in [
            (b"b", true, false, b"a", true),
            (b"a", true, false, b"a", false),
            (b"b", true, true, b"b", false),
            (b"b", false, false, b"b", false),
        ] {
            f.gallery.update(cx, |g, _| {
                (g.all, g.inputs.full) = (all, full);
                for (thumb, version) in [(true, b"a"), (false, whole)] {
                    let frame = image::Frame::new(image::RgbaImage::new(8, 4));
                    let content = Ok(Some(Arc::new(gpui::RenderImage::new([frame]))));
                    let version = version.to_vec();
                    g.images
                        .insert((2, thumb), media::Loaded { version, content });
                }
                let target = g.target(2).unwrap();
                assert_eq!(target.version, version, "{all} {full}");
                assert_eq!(target.small, small, "{all} {full}");
                let drawn = g.images[&(2, small)].content.as_ref().unwrap();
                assert!(Arc::ptr_eq(
                    target.image.as_ref().unwrap(),
                    drawn.as_ref().unwrap()
                ));
            });
        }
    }

    // Catches a menu that acts on the selected picture instead of the one pressed, or that moves
    // the gallery for agents and other windows.
    #[gpui::test]
    fn a_thumbnail_menu_acts_on_that_file_without_selecting_it(cx: &mut TestAppContext) {
        use gpui::MouseButton::Right;
        // Never driven, so no failed load can replace the pictures below.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| {
            v.rpc = Some(Rpc::unreachable(&runtime));
            let photos = Arc::make_mut(v.documents.get_mut("photos").unwrap());
            for asset in &mut photos.assets {
                asset.path = format!("/tmp/{}", asset.source);
            }
        });
        f.run(Op::All(true), cx);
        let load = |slot: (i32, bool), cx: &mut VisualTestContext| {
            f.gallery.update(cx, |g, cx| {
                let frame = image::Frame::new(image::RgbaImage::new(8, 4));
                let content = Ok(Some(Arc::new(gpui::RenderImage::new([frame]))));
                let version = vec![slot.0 as u8];
                g.images.insert(slot, media::Loaded { version, content });
                cx.notify();
            })
        };
        load((1, false), cx);
        load((3, true), cx);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let generation = f.gallery.read_with(cx, |g, _| g.generation);
        let menu = |w: &Workbench| match w.popup {
            Some(Popup::Gallery(stamp, index)) => Some((stamp, index)),
            _ => None,
        };
        let tile = cx.debug_bounds("gallery-tile-3").unwrap().center();
        cx.simulate_mouse_down(tile, Right, Default::default());
        cx.simulate_mouse_up(tile, Right, Default::default());
        assert_eq!(f.root.read_with(cx, |w, _| menu(w)), Some((generation, 3)));
        f.gallery.read_with(cx, |g, _| {
            assert_eq!((g.index, g.pending, g.all), (1, None, true));
            assert_eq!(g.inputs.menu, Some(3));
            let target = g.target(3).unwrap();
            assert_eq!(target.asset, media::reference("key", 3));
            assert_eq!(target.version, [3]);
        });
        for (op, path, whole) in [
            (Op::Copy(3), "/tmp/3.png", true),
            (Op::Path(3), "/tmp/3.png", false),
            (Op::Reveal(3), "/tmp/3.png", false),
            (Op::Copy(1), "/tmp/1.png", false),
        ] {
            let on = f.gallery.update(cx, |g, cx| {
                g.act(op, "/tmp", "first", |_, _, _| panic!("selected"), cx);
                g.operation.take().map(|operation| operation.on.clone())
            });
            assert_eq!(on, Some((path.into(), whole)), "{op:?}");
        }
        assert_eq!(
            super::menu(3, true).map(|(_, op)| op).collect::<Vec<_>>(),
            [Op::Copy(3), Op::Path(3), Op::Reveal(3)]
        );
        f.change(cx, |v| {
            Arc::make_mut(v.documents.get_mut("photos").unwrap()).revision += 1;
        });
        assert!(f.root.read_with(cx, |w, _| w.popup.is_none()));
    }

    // Catches a gallery that opens or copies this computer's file of the same name.
    #[gpui::test]
    fn a_remote_gallery_can_only_copy_a_path(cx: &mut TestAppContext) {
        use crate::machine::Machine;
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let file = tempfile::NamedTempFile::with_suffix(".png").unwrap();
        for (machine, here) in [(Machine::default(), true), (Machine::away("forge"), false)] {
            let (f, cx) = Fixture::open(cx);
            f.change(cx, |v| {
                v.rpc = Some(Rpc::away(&runtime, machine.clone()));
                v.machine = machine;
                let photos = Arc::make_mut(v.documents.get_mut("photos").unwrap());
                photos.assets[0].path = file.path().to_str().unwrap().into();
            });
            let load = |cx: &mut VisualTestContext| {
                f.gallery.update(cx, |g, cx| {
                    let frame = image::Frame::new(image::RgbaImage::new(8, 4));
                    let content = Ok(Some(Arc::new(gpui::RenderImage::new([frame]))));
                    let version = vec![1];
                    g.images
                        .insert((1, false), media::Loaded { version, content });
                    cx.notify();
                })
            };
            load(cx);
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(cx.debug_bounds("gallery-path").is_some());
            for key in ["gallery-copy", "gallery-show"] {
                assert_eq!(cx.debug_bounds(key).is_some(), here, "{key}");
            }
            let stamp = f.gallery.read_with(cx, |g, _| g.generation);
            f.popup(Some(Popup::Gallery(stamp, 1)), cx);
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(cx.debug_bounds("Copy path").is_some());
            for item in ["Copy", "Show file"] {
                assert_eq!(cx.debug_bounds(item).is_some(), here, "{item}");
            }
            f.popup(None, cx);
            for op in [Op::Copy(1), Op::Reveal(1), Op::Play(1), Op::Path(1)] {
                load(cx);
                let ran = f.gallery.update(cx, |g, cx| {
                    g.file(1, op, "/tmp", "first", cx);
                    g.operation.take().is_some()
                });
                assert_eq!(ran, here || op == Op::Path(1));
            }
        }
    }
}
