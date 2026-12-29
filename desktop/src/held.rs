//! A key held while something closes must be released before it can act on what was behind.

use crate::{
    commands::{Destination, Layer},
    window::Workbench,
};
use gpui::{Context, KeyDownEvent, KeyUpEvent, Window};

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Depth {
    Under(Layer),
    Talk,
    Confirm,
    Drag,
}

/// Where a key would act.
#[derive(Clone, PartialEq)]
struct Place {
    depth: Depth,
    /// The session, tab and lifetime of the terminal it would type in.
    terminal: Option<[String; 3]>,
}

struct Press {
    key: String,
    released: bool,
    place: Place,
}

#[derive(Default)]
pub(crate) struct HeldKey {
    last: Option<Press>,
    infer: bool,
}

impl HeldKey {
    pub(crate) fn release(&mut self, event: &KeyUpEvent) {
        if let Some(press) = &mut self.last
            && press.key == event.keystroke.key
        {
            press.released = true;
        }
    }

    pub(crate) fn forget(&mut self) {
        self.last = None;
    }

    /// Whether this is a repeat of a key pressed on something that has since gone.
    fn stale(&mut self, event: &KeyDownEvent, place: Place) -> bool {
        let stroke = &event.keystroke;
        let press = self.last.as_ref().filter(|press| press.key == stroke.key);
        // macOS sends no release for a key pressed with Command.
        let inferred =
            self.infer && !stroke.modifiers.platform && press.is_some_and(|press| !press.released);
        if !event.is_held && !inferred {
            self.last = Some(Press {
                key: stroke.key.clone(),
                released: stroke.modifiers.platform,
                place,
            });
            return false;
        }
        match press {
            Some(press) if press.released => false,
            Some(Press { place: pressed, .. }) => {
                place.depth < pressed.depth
                    || place.terminal.is_some() && place.terminal != pressed.terminal
            }
            None => place.terminal.is_some(),
        }
    }
}

impl Workbench {
    /// X11 and macOS can send a repeat as a fresh press, so one before a release counts as held.
    pub fn infer_held_keys(&mut self, infer: bool) {
        self.held_key.infer = infer;
    }

    fn key_place(&self, window: &Window) -> Place {
        let depth = match self.layer() {
            Layer::Confirm => Depth::Confirm,
            _ if self.presenting() => Depth::Talk,
            layer => Depth::Under(layer),
        };
        let terminal = match self.address().destination {
            Destination::Terminal(target)
                if depth == Depth::Under(Layer::Workbench) && self.focus.is_focused(window) =>
            {
                Some([self.view.chrome.slug.clone(), target.id, target.lifetime])
            }
            _ => None,
        };
        Place { depth, terminal }
    }

    pub(crate) fn hold_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancels = event.keystroke.key == "escape" && self.rail.read(cx).dragging();
        let place = if cancels {
            Place {
                depth: Depth::Drag,
                terminal: None,
            }
        } else {
            self.key_place(window)
        };
        let stale = self.held_key.stale(event, place);
        if cancels {
            self.rail
                .update(cx, |rail, cx| rail.cancel_drag(window, cx));
        }
        if stale || cancels {
            window.prevent_default();
            cx.stop_propagation();
        }
    }
}
