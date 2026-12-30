use super::notes::Notes;
use super::{Inputs, Op};
use crate::{
    commands::{Intent, Layer, shortcut},
    full_screen::Viewer,
    pane::{Event, LinkTargets},
    session::{Action, State, View},
    setup::traverse,
    strings::slides as words,
    window::{Keyboard, Workbench},
};
use gpui::{
    App, AppContext, Bounds, Context, KeyDownEvent, TitlebarOptions, Window, WindowBounds,
    WindowDecorations, WindowOptions, point, px, size,
};
use std::sync::Arc;

impl Workbench {
    pub(crate) fn reconcile_slides(&mut self, next: &View, cx: &mut Context<Self>) {
        let links = Arc::new(LinkTargets::new(next));
        let (changed, ended) = self
            .slides
            .update(cx, |slides, cx| slides.reconcile(next, &links, cx));
        if ended {
            self.close_viewer();
        }
        let gone = changed || next.deck_doc().is_none();
        if gone && self.keyboard == Keyboard::Slides && !self.presenting() {
            self.keyboard = Keyboard::None;
        }
    }

    /// Asks for the selected deck's diagrams, which its artifact never does.
    pub(crate) fn request_slide_diagrams(&mut self, cx: &mut Context<Self>) {
        if let Some((id, hash)) = self.slides.read(cx).diagrams()
            && !self.view.diagrams.contains_key(&id)
            && matches!(self.view.status, State::Connected)
            && self
                .view
                .documents
                .get(&id)
                .is_some_and(|doc| doc.hash == hash)
        {
            self.commands.send(&self.view, Action::Draw(id, hash));
        }
    }

    pub(crate) fn push_slides(&self, drawing: bool, cx: &mut Context<Self>) {
        let inputs = Inputs {
            controls: self.controls(self.slides.read(cx).sink()),
            width: self.work_width(),
            copied: self.copied.as_ref().map(|(copied, _)| copied.clone()),
        };
        self.slides
            .update(cx, |slides, cx| slides.accept(inputs, drawing, cx));
    }

    pub(crate) fn on_slides(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.presenting()
            && let Event::Press {
                intent: Intent::Slides(_, op),
                ..
            } = event
        {
            // What the window behind the talk shows does not matter.
            if self.confirm.is_none() && self.slides_enabled(0, *op, cx) {
                self.slides_action(*op, window, cx);
            }
            return;
        }
        let Event::Viewport(id, report) = event else {
            return self.on_pane(event, window, cx);
        };
        let action = Action::Viewport(id.clone(), report.clone());
        if !self.commands.send(&self.view, action) {
            self.slides.update(cx, |slides, _| slides.refuse_report());
        }
    }

    pub(crate) fn slides_enabled(&self, stamp: u64, op: Op, cx: &App) -> bool {
        let live = self.view.deck_doc().map(|(id, _)| id);
        self.slides.read(cx).enabled(live, stamp, op)
    }

    /// Whether a deck is the document on screen.
    pub(crate) fn shows_deck(&self, id: &str) -> bool {
        self.view.deck_doc().is_some_and(|(shown, _)| shown == id)
    }

    pub(crate) fn slides_action(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        match op {
            Op::Present => self.enter_viewer(Viewer::Slides, Keyboard::Slides, window, cx),
            Op::Stop => return self.stop_presenting(window, cx),
            Op::Notes => return self.flip_notes(window, cx),
            _ => (),
        }
        if !matches!(op, Op::Play(_)) {
            self.keyboard = Keyboard::Slides;
        }
        let root = self.view.chrome.root.clone();
        self.slides
            .update(cx, |slides, cx| slides.act(op, &root, cx));
    }

    pub(crate) fn presenting(&self) -> bool {
        self.full_screen.shows(Viewer::Slides)
    }

    /// Returns to the pane, on the deck's own tab.
    pub(crate) fn stop_presenting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.slides.update(cx, |slides, cx| slides.stop(cx)) else {
            return;
        };
        self.close_viewer();
        if self.keyboard == Keyboard::Slides && self.view.deck_doc().is_none() {
            self.keyboard = Keyboard::None;
        }
        self.settle_full_screen(window, cx);
        self.focus.focus(window, cx);
        self.navigating = false;
        if matches!(self.view.status, State::Connected)
            && self.view.selected_tab() != Some(&id)
            && self.view.document_tab(&id)
        {
            self.dispatch(Action::Select(id), cx);
        }
        cx.notify();
    }

    fn flip_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(number) = self.slides.update(cx, |slides, cx| slides.flip_notes(cx)) else {
            return;
        };
        let here = window.display(cx).map(|display| display.id());
        // Linux gives no choice of monitor.
        let other = cfg!(target_os = "macos")
            .then(|| cx.displays().into_iter().map(|display| display.id()))
            .and_then(|mut displays| displays.find(|id| Some(*id) != here));
        let scale = self.view.scale();
        let bounds = Bounds::centered(other, size(px(520. * scale), px(720. * scale)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: other,
            focus: false,
            titlebar: Some(TitlebarOptions {
                title: Some(words::NOTES.into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: Some(point(px(18.), px(18.))),
            }),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some(crate::strings::APP_ID.into()),
            ..Default::default()
        };
        let (slides, owner, main) = (
            self.slides.clone(),
            cx.weak_entity(),
            window.window_handle(),
        );
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| Notes::new(slides, owner, main, window, cx))
        });
        cx.spawn(async move |this, cx| {
            let result = opened.await;
            let _ = this.update(cx, |this, cx| {
                this.slides
                    .update(cx, |slides, cx| slides.notes_opened(number, result, cx))
            });
        })
        .detach();
    }

    /// Takes every key during a talk, except the ones for a question about closing.
    pub(crate) fn presenting_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let stroke = &e.keystroke;
        // Escape still held after it stopped a talk must not reach the terminal.
        if e.is_held && stroke.key == "escape" && self.held_control.as_ref() == Some(&stroke.key) {
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if !self.presenting() || self.confirm.is_some() {
            return false;
        }
        let control = !self.focus.is_focused(window);
        if control && matches!(stroke.key.as_str(), "enter" | "space") {
            // GPUI pairs the key with its release to emit one click.
            return true;
        }
        if traverse(e, window, cx) {
            return true;
        }
        window.prevent_default();
        cx.stop_propagation();
        if let Some(op) = self.slides.read(cx).talk_key(stroke) {
            if op == Op::Stop {
                self.held_control = Some(stroke.key.clone());
            }
            if self.slides_enabled(0, op, cx) {
                self.slides_action(op, window, cx);
            }
        } else if let Some(command) = shortcut(stroke, false, cfg!(target_os = "macos"))
            && !e.is_held
        {
            self.invoke(command, window, cx);
        }
        true
    }

    pub(crate) fn slides_key(
        &mut self,
        stroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.layer() != Layer::Workbench
            || self.searching()
            || self.navigating
            || self.keyboard != Keyboard::Slides
            || stroke.modifiers.modified()
        {
            return false;
        }
        let by = match stroke.key.as_str() {
            "left" => -1,
            "right" => 1,
            "escape" => {
                self.keyboard = Keyboard::None;
                cx.notify();
                return true;
            }
            _ => return false,
        };
        let generation = self.slides.read(cx).generation();
        self.run(Intent::Slides(generation, Op::Step(by)), window, cx);
        true
    }
}
