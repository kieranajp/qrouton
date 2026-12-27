mod files;
pub(crate) mod media;
mod viewer;

use crate::{
    commands::{Intent, Layer, Popup},
    session::{Action, State, View},
    window::Workbench,
};
use gpui::{Context, Window};
use qrouton_rpc::v1;
use std::{collections::HashMap, time::Duration};
use tokio::task::AbortHandle;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Op {
    Step(i32),
    Choose(i32),
    All(bool),
    Full,
    Leave,
    Copy,
    Path,
    Reveal,
    Play,
}

struct Full {
    restore_window: bool,
    previous_focus: bool,
    timer: Option<gpui::Task<()>>,
}

#[derive(Default)]
pub(crate) struct Gallery {
    pub focused: bool,
    index: i32,
    all: bool,
    full: Option<Full>,
    restore_window: bool,
    pending: Option<u64>,
    generation: u64,
    grid: gpui::UniformListScrollHandle,
    reveal: bool,
    images: HashMap<(i32, bool), media::Loaded>,
    jobs: HashMap<(i32, bool), AbortHandle>,
    operation: Option<files::Operation>,
    error: Option<&'static str>,
    copied: Option<(Op, gpui::Task<()>)>,
}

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
    fn gallery_doc(&self) -> Option<&v1::Document> {
        let doc = self.documents.get(self.selected_tab()?)?;
        media::token(doc)?;
        Some(doc)
    }
}

impl Gallery {
    pub(crate) fn release(&mut self, cx: &mut gpui::App) {
        self.operation = None;
        self.prune(|_| false, cx);
    }
    fn prune(&mut self, keep: impl Fn((i32, bool)) -> bool, cx: &mut gpui::App) {
        self.jobs.retain(|&key, job| {
            if keep(key) {
                true
            } else {
                job.abort();
                false
            }
        });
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
    fn select(&mut self, index: i32, cx: &mut Context<Workbench>) {
        self.generation += 1;
        self.operation = None;
        self.copied = None;
        self.error = None;
        self.reveal = true;
        self.index = index;
        let all = self.all;
        self.prune(|(i, thumb)| if thumb { all } else { i == index }, cx);
    }
    fn current(&self) -> Option<&media::Loaded> {
        self.images.get(&(self.index, false))
    }
    fn close_full(&mut self) {
        if let Some(full) = self.full.take() {
            self.restore_window = full.restore_window;
            self.focused = full.previous_focus;
        }
    }
    pub(crate) fn fullscreen(&self) -> bool {
        self.full.is_some()
    }
    pub(crate) fn restore(&mut self, window: &mut Window) {
        if std::mem::take(&mut self.restore_window) && window.is_fullscreen() {
            window.toggle_fullscreen()
        }
    }
}

impl Workbench {
    pub(crate) fn reconcile_gallery(&mut self, next: &View, cx: &mut Context<Self>) {
        let old = self.view.gallery_doc();
        let new = next
            .gallery_doc()
            .filter(|_| matches!(next.status, State::Connected));
        if old.is_none() && new.is_none() {
            return;
        }
        let g = &mut self.gallery;
        let same = self.view.epoch == next.epoch
            && self.view.instance == next.instance
            && self.view.chrome.slug == next.chrome.slug
            && self.view.selection == next.selection
            && self.view.selected_tab() == next.selected_tab()
            && old
                .zip(new)
                .is_some_and(|(a, b)| a.assets[0].url == b.assets[0].url);
        if !same {
            g.close_full();
            g.release(cx);
            *g = Gallery {
                generation: g.generation + 1,
                restore_window: g.restore_window,
                ..Default::default()
            };
        }
        let mut failed = false;
        if let Some(doc) = new {
            if let Some((request, ok)) = next.gallery_reply
                && g.pending == Some(request)
            {
                g.pending = None;
                failed = !ok;
            }
            if g.pending.is_none()
                && (g.index != doc.current_index || old.is_some_and(|o| o.revision != doc.revision))
            {
                g.select(doc.current_index, cx);
            }
            if failed {
                g.error = Some("Couldn’t change the gallery selection.")
            }
        }
        if matches!(self.popup,Some(Popup::Gallery(stamp)) if stamp!=g.generation) {
            self.popup = None
        }
    }

    fn fetch_image(&mut self, index: i32, thumb: bool, cx: &mut Context<Self>) {
        let slot = (index, thumb);
        if self.gallery.images.contains_key(&slot) || self.gallery.jobs.contains_key(&slot) {
            return;
        }
        let Some(doc) = self.view.gallery_doc() else {
            return;
        };
        let Some(rpc) = self.view.rpc.as_ref() else {
            return;
        };
        let item = doc.assets[index as usize - 1].clone();
        let asset = media::reference(media::token(doc).unwrap(), index);
        let id = std::rc::Rc::new(std::cell::OnceCell::new());
        let job = rpc.dispatch(cx, move |rpc| media::load(rpc, asset, item, thumb), {
            let id = id.clone();
            move |this, result, _| {
                let g = &mut this.gallery;
                if g.jobs.get(&slot).map(|h| h.id()).as_ref() != id.get() {
                    return;
                }
                g.jobs.remove(&slot);
                g.images.insert(
                    slot,
                    result.unwrap_or_else(|_| media::Loaded {
                        version: Vec::new(),
                        content: Err(media::MISSING),
                    }),
                );
            }
        });
        id.set(job.id()).unwrap();
        self.gallery.jobs.insert(slot, job);
    }
    fn gallery_intent(&self, op: Op) -> Intent {
        Intent::Gallery(self.gallery.generation, op)
    }
    pub(crate) fn gallery_enabled(&self, stamp: u64, op: Op) -> bool {
        let g = &self.gallery;
        let Some(doc) = self
            .view
            .gallery_doc()
            .filter(|_| g.generation == stamp && g.index > 0)
        else {
            return false;
        };
        let item = &doc.assets[g.index as usize - 1];
        let count = doc.assets.len() as i32;
        use Op::*;
        match op {
            Step(n) => (1..=count).contains(&(g.index + n)),
            Choose(i) => g.all && (1..=count).contains(&i),
            Full => {
                !g.fullscreen()
                    && g.current()
                        .is_some_and(|a| matches!(a.content, Ok(Some(_))))
            }
            Leave => g.fullscreen(),
            All(_) => !g.fullscreen(),
            _ => g.file_enabled(item, op),
        }
    }

    pub(crate) fn gallery_action(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        let g = &mut self.gallery;
        match op {
            Op::Full => {
                let restore_window = !window.is_fullscreen() && window.window_controls().fullscreen;
                if restore_window {
                    window.toggle_fullscreen()
                }
                g.full = Some(Full {
                    restore_window,
                    previous_focus: g.focused,
                    timer: None,
                });
                g.focused = true;
                self.wake_gallery(cx);
            }
            Op::Leave => {
                g.close_full();
                g.restore(window);
                self.focus.focus(window, cx);
                self.navigating = false;
            }
            Op::All(all) => {
                g.focused = true;
                g.all = all;
                if !all {
                    g.prune(|(_, thumb)| !thumb, cx);
                }
                g.reveal = true;
            }
            Op::Step(_) | Op::Choose(_) => {
                let index = match op {
                    Op::Step(delta) => g.index + delta,
                    Op::Choose(i) => {
                        g.all = false;
                        g.prune(|(_, thumb)| !thumb, cx);
                        i
                    }
                    _ => unreachable!(),
                };
                g.focused = true;
                if index != g.index {
                    let doc = self.view.gallery_doc().unwrap();
                    let action = Action::FocusAsset {
                        id: self.view.selected_tab().unwrap().into(),
                        index,
                        token: media::token(doc).unwrap().into(),
                        request: g.generation + 1,
                    };
                    if self.commands.send(&self.view, action) {
                        g.select(index, cx);
                        g.pending = Some(g.generation);
                    } else {
                        g.error = Some("Couldn’t change the gallery selection.")
                    }
                }
            }
            _ => self.gallery_file(op, cx),
        }
        cx.notify();
    }

    fn wake_gallery(&mut self, cx: &mut Context<Self>) {
        if let Some(full) = self.gallery.full.as_mut() {
            if full.timer.is_none() {
                cx.notify()
            }
            full.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(2500))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(full) = this.gallery.full.as_mut() {
                        full.timer = None;
                        cx.notify();
                    }
                });
            }));
        }
    }

    pub(crate) fn gallery_key(
        &mut self,
        stroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.layer() != Layer::Workbench
            || self.searching()
            || !self.gallery.focused
            || (!self.gallery.fullscreen() && self.navigating)
        {
            return false;
        }
        let key = stroke.key.as_str();
        if key == "menu" || key == "f10" && stroke.modifiers.shift {
            self.context_menu(
                window.mouse_position(),
                Popup::Gallery(self.gallery.generation),
                window,
                cx,
            );
            self.menu_focus.enter(window, cx);
            return true;
        }
        if stroke.modifiers.modified() {
            return false;
        }
        let op = match key {
            "left" => Op::Step(-1),
            "right" => Op::Step(1),
            "escape" if self.gallery.fullscreen() => Op::Leave,
            "escape" => {
                self.gallery.focused = false;
                cx.notify();
                return true;
            }
            _ => return false,
        };
        self.run(self.gallery_intent(op), window, cx);
        true
    }
}

#[gpui::test]
fn gallery_fullscreen_wakes_on_motion_preserves_rapid_steps_and_discards_closed_jobs(
    cx: &mut gpui::TestAppContext,
) {
    use crate::session::{Mode, channels};
    use gpui::{point, px};
    use std::{path::PathBuf, sync::Arc};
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
    root.update(cx, |this, cx| {
        let frame = image::Frame::new(image::RgbaImage::new(8, 4));
        this.gallery.images.insert(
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
    assert_eq!(root.read_with(cx, |w, _| w.gallery.index), 3);
    let pending = root.read_with(cx, |w, _| w.gallery.pending.unwrap());
    sender.send_modify(|v| Arc::make_mut(v).gallery_reply = Some((pending - 1, false)));
    cx.run_until_parked();
    assert_eq!(root.read_with(cx, |w, _| w.gallery.index), 3);
    cx.simulate_mouse_move(point(px(300.), px(270.)), None, Default::default());
    draw(cx);
    assert!(cx.debug_bounds("gallery-bar").is_some());
    cx.simulate_keystrokes("escape");
    assert!(!root.read_with(cx, |w, _| w.gallery.fullscreen() || w.gallery.focused));
    sender.send_modify(|v| Arc::make_mut(v).gallery_reply = Some((pending, false)));
    cx.run_until_parked();
    assert_eq!(root.read_with(cx, |w, _| w.gallery.index), 1);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let job = runtime.spawn(std::future::pending::<()>());
    root.update(cx, |w, _| {
        w.gallery.jobs.insert((1, false), job.abort_handle());
    });
    sender.send_modify(|v| Arc::make_mut(v).surfaces.tabs.clear());
    cx.run_until_parked();
    runtime.block_on(tokio::task::yield_now());
    assert!(job.is_finished());
}
