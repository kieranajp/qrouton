use crate::terminal::{Screen, Target};
use alacritty_terminal::term::TermMode;
use gpui::{Keystroke, Modifiers, MouseButton};

#[derive(Default)]
pub struct Composition {
    pub marked: String,
    pub target: Option<Target>,
}

impl Composition {
    pub fn mark(&mut self, target: Target, text: &str) {
        self.target.get_or_insert(target);
        self.marked = text.into();
    }

    pub fn commit(&mut self, target: &Target, text: &str) -> Option<Vec<u8>> {
        let pending = std::mem::take(self);
        if pending.target.is_some_and(|t| t != *target) || text.is_empty() {
            return None;
        }
        Some(text.as_bytes().to_vec())
    }
}

pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let text = text.replace("\r\n", "\n");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{}\x1b[201~", text.replace(['\x1b', '\u{9b}'], "")).into_bytes()
    } else {
        text.replace('\n', "\r").into_bytes()
    }
}

#[derive(Debug, PartialEq)]
pub enum Key {
    Bytes(Vec<u8>),
    Copy,
    Paste,
    Reserved,
    Text,
}

pub fn key(stroke: &Keystroke, mode: TermMode, mac: bool) -> Key {
    let m = stroke.modifiers;
    let key = stroke.key.as_str();
    use crate::commands::{EditCommand, Shortcut, shortcut};
    if let Some(command) = shortcut(stroke, true, mac) {
        return match command {
            Shortcut::Edit(EditCommand::Copy) => Key::Copy,
            Shortcut::Edit(EditCommand::Paste) => Key::Paste,
            _ => Key::Reserved,
        };
    }
    if m.platform {
        return Key::Text;
    }
    // Alt is sent as an escape before the key’s own code.
    let send = |code: u8| Key::Bytes(if m.alt { vec![27, code] } else { vec![code] });
    if m.control {
        match key {
            "space" | "@" => return send(0),
            "?" => return send(127),
            _ if key.len() == 1
                && (b'@'..=b'_').contains(&key.as_bytes()[0].to_ascii_uppercase()) =>
            {
                return send(key.as_bytes()[0] & 31);
            }
            _ => (),
        }
    }
    let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let bytes: &[u8] = match key {
        "enter" if m.shift && !mode.contains(TermMode::BRACKETED_PASTE) => return Key::Reserved,
        "enter" if m.shift => return Key::Bytes(paste("\n", mode)),
        "enter" => return send(b'\r'),
        "backspace" if m.alt && m.control => return send(8),
        "backspace" => return send(127),
        "escape" => return send(27),
        "tab" if m.shift => b"\x1b[Z",
        "tab" => b"\t",
        "delete" if modifier > 1 => return Key::Bytes(format!("\x1b[3;{modifier}~").into()),
        "delete" => b"\x1b[3~",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "up" | "down" | "right" | "left" | "home" | "end" => {
            let suffix = match key {
                "up" => b'A',
                "down" => b'B',
                "right" => b'C',
                "left" => b'D',
                "home" => b'H',
                _ => b'F',
            };
            if modifier > 1 {
                return Key::Bytes(vec![27, b'[', b'1', b';', b'0' + modifier, suffix]);
            }
            return Key::Bytes(cursor(mode, suffix));
        }
        // Option types characters on a Mac, and some layouts have no other way to type `@`.
        _ if !m.alt || mac => return Key::Text,
        "space" => return send(b' '),
        _ if key.len() == 1 && m.shift => return send(key.as_bytes()[0].to_ascii_uppercase()),
        _ if key.len() == 1 => return send(key.as_bytes()[0]),
        _ => return Key::Text,
    };
    Key::Bytes(bytes.to_vec())
}

fn cursor(mode: TermMode, suffix: u8) -> Vec<u8> {
    let prefix = if mode.contains(TermMode::APP_CURSOR) {
        b'O'
    } else {
        b'['
    };
    vec![27, prefix, suffix]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gesture {
    Press,
    Drag,
    Hover,
    Release,
}

pub struct Mouse {
    pub(crate) epoch: u64,
    pub(crate) motion: bool,
    pub(crate) data: Vec<u8>,
}

impl Mouse {
    pub(crate) fn wheel(screen: &Screen, steps: i32, cell: (usize, usize)) -> Option<Self> {
        Some(Self {
            epoch: screen.mouse_epoch,
            motion: false,
            data: encode_wheel(*screen.term.mode(), steps, cell)?,
        })
    }

    pub(crate) fn button(
        screen: &Screen,
        button: MouseButton,
        gesture: Gesture,
        modifiers: Modifiers,
        cell: (usize, usize),
    ) -> Option<Self> {
        Some(Self {
            epoch: screen.mouse_epoch,
            motion: matches!(gesture, Gesture::Drag | Gesture::Hover),
            data: encode_button(*screen.term.mode(), button, gesture, modifiers, cell)?,
        })
    }
}

fn encode_button(
    mode: TermMode,
    button: MouseButton,
    gesture: Gesture,
    modifiers: Modifiers,
    cell: (usize, usize),
) -> Option<Vec<u8>> {
    let button = match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::Navigate(_) => return None,
    };
    let (wanted, code) = match gesture {
        Gesture::Press | Gesture::Release => (TermMode::MOUSE_MODE, button),
        Gesture::Drag => (TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION, 32 + button),
        Gesture::Hover => (TermMode::MOUSE_MOTION, 35),
    };
    let held = 4 * u8::from(modifiers.shift)
        + 8 * u8::from(modifiers.alt)
        + 16 * u8::from(modifiers.control);
    mode.intersects(wanted)
        .then(|| report(mode, code + held, gesture == Gesture::Release, cell))?
}

fn encode_wheel(mode: TermMode, steps: i32, cell: (usize, usize)) -> Option<Vec<u8>> {
    let up = steps > 0;
    let bytes = if mode.intersects(TermMode::MOUSE_MODE) {
        report(mode, if up { 64 } else { 65 }, false, cell)?
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        cursor(mode, if up { b'A' } else { b'B' })
    } else {
        return None;
    };
    Some(bytes.repeat(steps.unsigned_abs() as usize))
}

fn report(
    mode: TermMode,
    button: u8,
    release: bool,
    (mut col, mut row): (usize, usize),
) -> Option<Vec<u8>> {
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{button};{};{}{end}", col + 1, row + 1).into_bytes());
    }
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    let limit = if utf8 { 2015 } else { 223 };
    if release {
        // A dropped release would leave the program holding the button.
        col = col.min(limit - 1);
        row = row.min(limit - 1);
    } else if col >= limit || row >= limit {
        return None;
    }
    let button = 32 + if release { button | 3 } else { button };
    Some(if utf8 {
        let coord = |n: usize| char::from_u32(n as u32 + 33).unwrap();
        format!("\x1b[M{}{}{}", char::from(button), coord(col), coord(row)).into_bytes()
    } else {
        vec![27, b'[', b'M', button, col as u8 + 33, row as u8 + 33]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_tracking_precedes_alternate_arrows_and_classic_coordinates_never_wrap() {
        let mouse = TermMode::MOUSE_REPORT_CLICK;
        let sgr = mouse | TermMode::SGR_MOUSE;
        let alt = TermMode::ALT_SCREEN;
        let arrows = alt | TermMode::ALTERNATE_SCROLL;
        assert_eq!(encode_wheel(sgr, 1, (0, 0)).unwrap(), b"\x1b[<64;1;1M");
        assert_eq!(
            encode_wheel(sgr | arrows, -1, (223, 4)).unwrap(),
            b"\x1b[<65;224;5M"
        );
        assert_eq!(
            encode_wheel(mouse | alt, 1, (0, 0)).unwrap(),
            b"\x1b[M\x60!!"
        );
        assert_eq!(
            encode_wheel(mouse, -1, (222, 1)).unwrap(),
            b"\x1b[Ma\xff\x22"
        );
        assert!(encode_wheel(mouse, 1, (223, 0)).is_none());
        assert!(encode_wheel(mouse, -1, (0, 223)).is_none());
        let utf8 = mouse | TermMode::UTF8_MOUSE;
        assert_eq!(
            encode_wheel(utf8, 1, (95, 2014)).unwrap(),
            b"\x1b[M\x60\xc2\x80\xdf\xbf"
        );
        assert!(encode_wheel(utf8, -1, (0, 2015)).is_none());
        assert!(encode_wheel(alt, 1, (0, 0)).is_none());
        assert_eq!(encode_wheel(arrows, 2, (0, 0)).unwrap(), b"\x1b[A\x1b[A");
        assert_eq!(
            encode_wheel(arrows | TermMode::APP_CURSOR, -1, (0, 0)).unwrap(),
            b"\x1bOB"
        );
    }

    // Catches wrong button codes and coordinates that wrap into another cell.
    #[test]
    fn mouse_reports_match_each_encoding_and_only_a_release_clamps_to_its_limit() {
        use Gesture::*;
        use MouseButton::Left;
        let click = TermMode::MOUSE_REPORT_CLICK;
        let drag = TermMode::MOUSE_DRAG;
        let any = TermMode::MOUSE_MOTION;
        let sgr = TermMode::SGR_MOUSE;
        let utf8 = TermMode::UTF8_MOUSE;
        let none = Modifiers::default();
        let held = Modifiers {
            shift: true,
            alt: true,
            control: true,
            ..none
        };
        let alt = Modifiers { alt: true, ..none };
        let control = Modifiers {
            control: true,
            ..none
        };
        for (mode, gesture, modifiers, cell, expected) in [
            (click | sgr, Press, none, (0, 0), &b"\x1b[<0;1;1M"[..]),
            (click | sgr, Press, alt, (299, 4), b"\x1b[<8;300;5M"),
            (drag | sgr, Drag, control, (2, 3), b"\x1b[<48;3;4M"),
            (any | sgr, Drag, none, (2, 3), b"\x1b[<32;3;4M"),
            (any | sgr, Hover, held, (2, 3), b"\x1b[<63;3;4M"),
            (any | sgr, Release, held, (2999, 3), b"\x1b[<28;3000;4m"),
            (click, Press, none, (222, 1), b"\x1b[M \xff\x22"),
            (drag, Drag, none, (0, 0), b"\x1b[M@!!"),
            (any, Hover, none, (0, 0), b"\x1b[MC!!"),
            (click, Release, none, (0, 0), b"\x1b[M#!!"),
            (click, Release, control, (223, 900), b"\x1b[M3\xff\xff"),
            (
                click | utf8,
                Press,
                none,
                (95, 2014),
                b"\x1b[M \xc2\x80\xdf\xbf",
            ),
            (drag | utf8, Drag, none, (0, 0), b"\x1b[M@!!"),
            (any | utf8, Hover, none, (0, 0), b"\x1b[MC!!"),
            (click | utf8, Release, alt, (2015, 0), b"\x1b[M+\xdf\xbf!"),
        ] {
            let bytes = encode_button(mode, Left, gesture, modifiers, cell).unwrap();
            assert_eq!(
                bytes,
                expected,
                "{} is not {}",
                bytes.escape_ascii(),
                expected.escape_ascii()
            );
        }
        for (mode, gesture, cell) in [
            (sgr, Press, (0, 0)),
            (sgr, Release, (0, 0)),
            (click | sgr, Drag, (0, 0)),
            (click | sgr, Hover, (0, 0)),
            (drag | sgr, Hover, (0, 0)),
            (click, Press, (223, 0)),
            (any, Drag, (0, 223)),
            (any, Hover, (223, 0)),
            (click | utf8, Press, (0, 2015)),
            (any | utf8, Hover, (2015, 0)),
        ] {
            assert!(encode_button(mode, Left, gesture, none, cell).is_none());
        }
    }

    // Catches a right-click read as a left one.
    #[test]
    fn mouse_reports_name_the_button_in_each_encoding() {
        use Gesture::*;
        use MouseButton::{Middle, Right};
        let all = TermMode::MOUSE_MOTION;
        let held = Modifiers {
            shift: true,
            alt: true,
            control: true,
            ..Default::default()
        };
        let none = Modifiers::default();
        for (button, gesture, modifiers, sgr, older) in [
            (Middle, Press, none, "\x1b[<1;3;4M", "\x1b[M!#$"),
            (Middle, Drag, none, "\x1b[<33;3;4M", "\x1b[MA#$"),
            (Middle, Release, none, "\x1b[<1;3;4m", "\x1b[M##$"),
            (Right, Press, none, "\x1b[<2;3;4M", "\x1b[M\"#$"),
            (Right, Drag, none, "\x1b[<34;3;4M", "\x1b[MB#$"),
            (Right, Release, none, "\x1b[<2;3;4m", "\x1b[M##$"),
            (Right, Press, held, "\x1b[<30;3;4M", "\x1b[M>#$"),
            (Right, Release, held, "\x1b[<30;3;4m", "\x1b[M?#$"),
        ] {
            for (mode, expected) in [
                (TermMode::SGR_MOUSE, sgr),
                (TermMode::empty(), older),
                (TermMode::UTF8_MOUSE, older),
            ] {
                let bytes = encode_button(all | mode, button, gesture, modifiers, (2, 3)).unwrap();
                assert_eq!(
                    bytes.escape_ascii().to_string(),
                    expected.as_bytes().escape_ascii().to_string()
                );
            }
        }
        let click = TermMode::MOUSE_REPORT_CLICK;
        assert!(encode_button(click, Right, Drag, none, (2, 3)).is_none());
    }

    #[test]
    fn composition_cannot_commit_into_a_new_grant_or_escape_bracketed_paste() {
        let mut state = Composition::default();
        let mut target = Target {
            id: "tab".into(),
            lifetime: "one".into(),
            generation: 1,
            revision: 1,
        };
        state.mark(target.clone(), "か");
        state.mark(target.clone(), "かな");
        assert_eq!(state.commit(&target, "仮名").unwrap(), "仮名".as_bytes());
        assert!(state.marked.is_empty());
        state.mark(target.clone(), "旧");
        target.generation += 1;
        state.mark(target.clone(), "更新");
        assert!(state.commit(&target, "old").is_none());
        assert_eq!(paste("a\r\nb", TermMode::empty()), b"a\rb");
        assert_eq!(
            paste("x\x1b[201~\ny", TermMode::BRACKETED_PASTE),
            b"\x1b[200~x[201~\ny\x1b[201~"
        );
    }

    #[test]
    fn arrows_preserve_modifiers_in_both_cursor_modes() {
        for mode in [TermMode::empty(), TermMode::APP_CURSOR] {
            for (arrow, suffix) in [("up", 'A'), ("down", 'B'), ("right", 'C'), ("left", 'D')] {
                let plain = if mode.is_empty() { '[' } else { 'O' };
                assert_eq!(
                    key(&Keystroke::parse(arrow).unwrap(), mode, false),
                    Key::Bytes(format!("\x1b{plain}{suffix}").into_bytes())
                );
                for (shift, alt, control, m) in [
                    (true, false, false, 2),
                    (false, true, false, 3),
                    (true, true, false, 4),
                    (false, false, true, 5),
                    (true, false, true, 6),
                    (false, true, true, 7),
                    (true, true, true, 8),
                ] {
                    let mut stroke = Keystroke::parse(arrow).unwrap();
                    stroke.modifiers.shift = shift;
                    stroke.modifiers.alt = alt;
                    stroke.modifiers.control = control;
                    assert_eq!(
                        key(&stroke, mode, false),
                        Key::Bytes(format!("\x1b[1;{m}{suffix}").into_bytes())
                    );
                }
            }
        }
    }

    /// Catches Alt+Enter submitting an unfinished prompt, and any other Alt key losing its Alt.
    #[test]
    fn alt_keys_send_what_terminals_expect() {
        for (stroke, bytes) in [
            ("alt-enter", "\x1b\r"),
            ("alt-backspace", "\x1b\x7f"),
            ("ctrl-alt-backspace", "\x1b\x08"),
            ("alt-escape", "\x1b\x1b"),
            ("alt-delete", "\x1b[3;3~"),
            ("alt-home", "\x1b[1;3H"),
            ("alt-end", "\x1b[1;3F"),
            ("shift-delete", "\x1b[3;2~"),
            ("ctrl-home", "\x1b[1;5H"),
            ("ctrl-alt-shift-end", "\x1b[1;8F"),
            ("ctrl-alt-l", "\x1b\x0c"),
            ("ctrl-alt-space", "\x1b\0"),
            ("alt-left", "\x1b[1;3D"),
            ("alt-tab", "\t"),
            ("alt-shift-tab", "\x1b[Z"),
            ("alt-pageup", "\x1b[5~"),
            ("alt-pagedown", "\x1b[6~"),
            ("enter", "\r"),
            ("backspace", "\x7f"),
            ("escape", "\x1b"),
            ("delete", "\x1b[3~"),
            ("home", "\x1b[H"),
            ("ctrl-l", "\x0c"),
        ] {
            for mac in [false, true] {
                assert_eq!(
                    key(&Keystroke::parse(stroke).unwrap(), TermMode::empty(), mac),
                    Key::Bytes(bytes.into()),
                    "{stroke}, on a Mac: {mac}"
                );
            }
        }
        for (stroke, bytes) in [
            ("alt-space", "\x1b "),
            ("alt-l", "\x1bl"),
            ("alt-shift-l", "\x1bL"),
            ("alt-.", "\x1b."),
        ] {
            assert_eq!(
                key(&Keystroke::parse(stroke).unwrap(), TermMode::empty(), false),
                Key::Bytes(bytes.into()),
                "{stroke}"
            );
        }
        let lines = Keystroke::parse("alt-shift-enter").unwrap();
        assert_eq!(
            key(&lines, TermMode::BRACKETED_PASTE, false),
            Key::Bytes(paste("\n", TermMode::BRACKETED_PASTE))
        );
    }

    /// Catches a Mac losing characters that its layout types with Option.
    #[test]
    fn option_still_types_characters_on_a_mac() {
        for stroke in [
            "alt-l->@",
            "alt-g->@",
            "alt-3->#",
            "alt-5->[",
            "alt-shift-7->\\",
            "alt-n->~",
            "alt-e->é",
            "alt-shift-l->Ł",
            "alt-space->\u{a0}",
        ] {
            let stroke = Keystroke::parse(stroke).unwrap();
            assert!(stroke.key_char.is_some());
            assert_eq!(
                key(&stroke, TermMode::empty(), true),
                Key::Text,
                "{stroke:?}"
            );
        }
    }

    /// Catches a half-written word being sent, or lost, because Alt was held.
    #[gpui::test]
    fn alt_keys_while_composing_stay_with_the_input_method(cx: &mut gpui::TestAppContext) {
        use gpui::EntityInputHandler;
        let (mut bench, cx) = crate::assembly::tests::Bench::open(cx);
        let root = bench.root.clone();
        bench.change(cx, |view| view.tree.provider = "claude".into());
        cx.update(|window, cx| {
            root.update(cx, |w, cx| {
                w.replace_and_mark_text_in_range(None, "か", None, window, cx)
            })
        });
        for stroke in [
            "ctrl-enter",
            "alt-enter",
            "alt-backspace",
            "alt-escape",
            "alt-delete",
            "alt-l",
        ] {
            let event = gpui::KeyDownEvent {
                keystroke: Keystroke::parse(stroke).unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            cx.simulate_event(event);
            assert_eq!(bench.sent.take(), Vec::<String>::new(), "{stroke}");
            root.read_with(cx, |w, _| assert_eq!(w.composition.marked, "か"));
        }
        cx.update(|window, cx| {
            root.update(cx, |w, cx| w.replace_text_in_range(None, "仮", window, cx))
        });
        cx.simulate_keystrokes("alt-enter");
        assert_eq!(
            bench.sent.take(),
            ["agent \\xe4\\xbb\\xae", "agent \\x1b\\r"]
        );
    }

    /// Catches Ctrl+Enter queueing a message in Claude, or typing Claude’s own keys elsewhere.
    #[gpui::test]
    fn ctrl_enter_sends_now_only_in_claudes_conversation(cx: &mut gpui::TestAppContext) {
        let (mut bench, cx) = crate::assembly::tests::Bench::open(cx);
        for (provider, active, icon, stroke, sent) in [
            ("claude", "agent", "", "ctrl-enter", "agent \\x18\\x13"),
            ("claude", "agent", "", "enter", "agent \\r"),
            ("claude", "agent", "", "ctrl-alt-enter", "agent \\x1b\\r"),
            ("codex", "agent", "", "ctrl-enter", "agent \\r"),
            ("", "agent", "", "ctrl-enter", "agent \\r"),
            ("claude", "shell", "shell", "ctrl-enter", "shell \\r"),
            ("claude", "shell", "command", "ctrl-enter", "shell \\r"),
        ] {
            bench.change(cx, |view| {
                view.tree.provider = provider.into();
                view.active = active.into();
                view.surfaces.tabs[0].icon = icon.into();
            });
            bench.sent.take();
            cx.simulate_keystrokes(stroke);
            assert_eq!(bench.sent.take(), [sent], "{provider} {active} {stroke}");
            cx.simulate_event(gpui::KeyUpEvent {
                keystroke: Keystroke::parse(stroke).unwrap(),
            });
        }
    }

    /// Catches a held Ctrl+Enter sending the next message too, even if Ctrl is let go first.
    #[gpui::test]
    fn a_held_ctrl_enter_sends_once(cx: &mut gpui::TestAppContext) {
        let (mut bench, cx) = crate::assembly::tests::Bench::open(cx);
        bench.change(cx, |view| view.tree.provider = "claude".into());
        // X11 and macOS can send a repeat as a fresh press.
        for marked in [true, false] {
            let root = bench.root.clone();
            root.update(cx, |w, _| w.infer_held_keys(!marked));
            let mut press = |cx: &mut gpui::VisualTestContext, stroke, is_held| {
                cx.simulate_event(gpui::KeyDownEvent {
                    keystroke: Keystroke::parse(stroke).unwrap(),
                    is_held,
                    prefer_character_input: false,
                });
                bench.sent.take().len()
            };
            for (stroke, repeat) in [("ctrl-enter", "ctrl-enter"), ("ctrl-enter", "enter")] {
                assert_eq!(press(cx, stroke, false), 1);
                assert_eq!(press(cx, repeat, marked), 0, "{repeat}");
                assert_eq!(press(cx, repeat, marked), 0, "{repeat}");
                cx.simulate_event(gpui::KeyUpEvent {
                    keystroke: Keystroke::parse(repeat).unwrap(),
                });
            }
            assert_eq!(press(cx, "enter", false), 1);
            assert_eq!(press(cx, "enter", marked), 1);
            cx.simulate_event(gpui::KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
        }
    }

    #[test]
    fn shift_enter_only_inserts_a_newline_with_bracketed_paste() {
        let shifted = Keystroke::parse("shift-enter").unwrap();
        let enter = Keystroke::parse("enter").unwrap();
        for mode in [TermMode::empty(), TermMode::BRACKETED_PASTE] {
            assert_eq!(key(&enter, mode, false), Key::Bytes(vec![b'\r']));
        }
        assert_eq!(key(&shifted, TermMode::empty(), false), Key::Reserved);
        assert_eq!(
            key(&shifted, TermMode::BRACKETED_PASTE, false),
            Key::Bytes(b"\x1b[200~\n\x1b[201~".to_vec())
        );
    }

    #[test]
    fn app_shortcuts_do_not_swallow_linux_control_keys() {
        let stroke = |s| key(&Keystroke::parse(s).unwrap(), TermMode::empty(), false);
        for (name, byte) in [
            ("ctrl-c", 3),
            ("ctrl-k", 11),
            ("ctrl-f", 6),
            ("ctrl-w", 23),
            ("ctrl-q", 17),
            ("ctrl-v", 22),
        ] {
            assert_eq!(stroke(name), Key::Bytes(vec![byte]));
        }
        assert_eq!(stroke("ctrl-shift-k"), Key::Reserved);
        assert_eq!(stroke("ctrl-shift-f"), Key::Reserved);
        assert_eq!(stroke("ctrl-shift-c"), Key::Copy);
        assert_eq!(stroke("ctrl-shift-v"), Key::Paste);
        assert_eq!(stroke("left"), Key::Bytes(b"\x1b[D".to_vec()));
        assert_eq!(
            key(
                &Keystroke::parse("up").unwrap(),
                TermMode::APP_CURSOR,
                false
            ),
            Key::Bytes(b"\x1bOA".to_vec())
        );
    }
}
