use super::{Inputs, Op};
use crate::{
    commands::{Intent, Layer},
    pane::{Event, LinkTargets},
    session::{Action, View},
    window::{Keyboard, Workbench},
};
use gpui::{App, Context, Window};
use std::sync::Arc;

impl Workbench {
    pub(crate) fn reconcile_slides(&mut self, next: &View, cx: &mut Context<Self>) {
        let links = Arc::new(LinkTargets::new(next));
        let changed = self
            .slides
            .update(cx, |slides, cx| slides.reconcile(next, &links, cx));
        if changed && self.keyboard == Keyboard::Slides {
            self.keyboard = Keyboard::None;
        }
    }

    /// Asks for the selected deck's diagrams, which its artifact never does.
    pub(crate) fn request_slide_diagrams(&mut self, cx: &mut Context<Self>) {
        if let Some((id, hash)) = self.slides.read(cx).diagrams()
            && !self.view.diagrams.contains_key(&id)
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

    pub(crate) fn slides_action(&mut self, op: Op, cx: &mut Context<Self>) {
        self.popup = None;
        if !matches!(op, Op::Play(_)) {
            self.keyboard = Keyboard::Slides;
        }
        let root = self.view.chrome.root.clone();
        self.slides
            .update(cx, |slides, cx| slides.act(op, &root, cx));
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
