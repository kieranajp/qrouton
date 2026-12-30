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
    /// The connection, session, tab and lifetime of the terminal it would type in.
    terminal: Option<(u64, [String; 3])>,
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
    /// The latest key down repeats one that is still held.
    pub(crate) repeating: bool,
    /// The key held has done all it may until it is pressed again.
    pub(crate) spent: bool,
}

/// Whether letting go of Shift first could make one key come up as the other, as `?` does as `/`.
fn renamed(down: &str, up: &str) -> bool {
    let character = |key: &str| key.chars().count() == 1;
    let symbol = |key: &str| !key.chars().all(char::is_alphanumeric);
    character(down) && character(up) && (symbol(down) || symbol(up))
}

impl HeldKey {
    pub(crate) fn release(&mut self, event: &KeyUpEvent) {
        if let Some(press) = &mut self.last
            && (press.key == event.keystroke.key || renamed(&press.key, &event.keystroke.key))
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
        self.repeating = event.is_held || inferred;
        if !self.repeating {
            self.spent = false;
            self.last = Some(Press {
                key: stroke.key.clone(),
                released: stroke.modifiers.platform,
                place,
            });
            return false;
        }
        match press {
            Some(press) if press.released => false,
            // Outside a terminal each step back takes a press of its own.
            _ if stroke.key == "escape" && place.terminal.is_none() => true,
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
                Some((
                    self.view.epoch,
                    [self.view.chrome.slug.clone(), target.id, target.lifetime],
                ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Keystroke;

    fn place(terminal: Option<&str>) -> Place {
        Place {
            depth: Depth::Under(if terminal.is_some() {
                Layer::Workbench
            } else {
                Layer::Form
            }),
            terminal: terminal.map(|id| (0, [id, id, id].map(String::from))),
        }
    }

    fn inferring() -> HeldKey {
        HeldKey {
            infer: true,
            ..Default::default()
        }
    }

    fn down(held: &mut HeldKey, key: &'static str, terminal: Option<&str>) -> bool {
        let event = KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        !held.stale(&event, place(terminal))
    }

    fn up(held: &mut HeldKey, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        held.release(&KeyUpEvent { keystroke });
    }

    // Catches a fresh press being dropped because the last release was lost or had another name.
    #[test]
    fn a_fresh_press_acts_after_a_release_that_was_missed_or_renamed() {
        let mut held = inferring();
        for (pressed, released) in [("?", "/"), ("!", "1"), ("/", "?")] {
            assert!(down(&mut held, pressed, Some("a")));
            up(&mut held, released);
            assert!(down(&mut held, pressed, Some("b")));
            up(&mut held, pressed);
        }
        // No release follows a key pressed with Command.
        assert!(down(&mut held, "cmd-enter", None));
        assert!(down(&mut held, "enter", Some("a")));
        // Another window had the keyboard.
        held.forget();
        assert!(down(&mut held, "enter", Some("b")));
    }

    // Catches a key let go while another is still down counting as released.
    #[test]
    fn releasing_one_key_leaves_another_held() {
        for other in ["a", "shift-a", "?"] {
            let mut held = inferring();
            assert!(down(&mut held, other, None));
            assert!(down(&mut held, "enter", None));
            up(&mut held, other);
            assert!(!down(&mut held, "enter", Some("a")), "{other}");
        }
    }

    // Catches Enter, held on the card over a lost host, creating the session whose form it covered.
    #[test]
    fn a_key_held_on_the_lost_card_does_not_act_on_the_form_that_returns() {
        let over = |layer| Place {
            depth: Depth::Under(layer),
            terminal: None,
        };
        let mut held = HeldKey::default();
        let mut enter = KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        assert!(!held.stale(&enter, over(Layer::Lost)));
        enter.is_held = true;
        assert!(held.stale(&enter, over(Layer::Form)));
    }
}
