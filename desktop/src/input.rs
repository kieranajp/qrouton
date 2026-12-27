use crate::terminal::Target;
use alacritty_terminal::term::TermMode;
use gpui::Keystroke;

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
    if m.control {
        match key {
            "space" | "@" => return Key::Bytes(vec![0]),
            "?" => return Key::Bytes(vec![127]),
            _ if key.len() == 1
                && (b'@'..=b'_').contains(&key.as_bytes()[0].to_ascii_uppercase()) =>
            {
                return Key::Bytes(vec![key.as_bytes()[0] & 31]);
            }
            _ => (),
        }
    }
    let bytes: &[u8] = match key {
        "enter" if m.shift && !mode.contains(TermMode::BRACKETED_PASTE) => return Key::Reserved,
        "enter" if m.shift => return Key::Bytes(paste("\n", mode)),
        "enter" => b"\r",
        "backspace" => b"\x7f",
        "escape" => b"\x1b",
        "tab" if m.shift => b"\x1b[Z",
        "tab" => b"\t",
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
            let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
            if modifier > 1 && matches!(key, "up" | "down" | "right" | "left") {
                return Key::Bytes(vec![27, b'[', b'1', b';', b'0' + modifier, suffix]);
            }
            return Key::Bytes(cursor(mode, suffix));
        }
        _ if m.alt && !mac && key.len() == 1 => return Key::Bytes(vec![27, key.as_bytes()[0]]),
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

pub struct Wheel {
    pub(crate) epoch: u64,
    pub(crate) data: Vec<u8>,
}

impl Wheel {
    pub(crate) fn encode(mode: TermMode, steps: i32, col: usize, row: usize) -> Option<Vec<u8>> {
        let up = steps > 0;
        let bytes = if mode.intersects(TermMode::MOUSE_MODE) {
            let button = if up { 64 } else { 65 };
            if mode.contains(TermMode::SGR_MOUSE) {
                format!("\x1b[<{button};{};{}M", col + 1, row + 1).into_bytes()
            } else if mode.contains(TermMode::UTF8_MOUSE) {
                let coord = |n: usize| (n < 2015).then(|| char::from_u32(n as u32 + 33).unwrap());
                format!(
                    "\x1b[M{}{}{}",
                    char::from(button + 32),
                    coord(col)?,
                    coord(row)?
                )
                .into_bytes()
            } else if col < 223 && row < 223 {
                vec![27, b'[', b'M', button + 32, col as u8 + 33, row as u8 + 33]
            } else {
                return None;
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            cursor(mode, if up { b'A' } else { b'B' })
        } else {
            return None;
        };
        Some(bytes.repeat(steps.unsigned_abs() as usize))
    }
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
        assert_eq!(Wheel::encode(sgr, 1, 0, 0).unwrap(), b"\x1b[<64;1;1M");
        assert_eq!(
            Wheel::encode(sgr | arrows, -1, 223, 4).unwrap(),
            b"\x1b[<65;224;5M"
        );
        assert_eq!(
            Wheel::encode(mouse | alt, 1, 0, 0).unwrap(),
            b"\x1b[M\x60!!"
        );
        assert_eq!(
            Wheel::encode(mouse, -1, 222, 1).unwrap(),
            b"\x1b[Ma\xff\x22"
        );
        assert!(Wheel::encode(mouse, 1, 223, 0).is_none());
        assert!(Wheel::encode(mouse, -1, 0, 223).is_none());
        let utf8 = mouse | TermMode::UTF8_MOUSE;
        assert_eq!(
            Wheel::encode(utf8, 1, 95, 2014).unwrap(),
            b"\x1b[M\x60\xc2\x80\xdf\xbf"
        );
        assert!(Wheel::encode(utf8, -1, 0, 2015).is_none());
        assert!(Wheel::encode(alt, 1, 0, 0).is_none());
        assert_eq!(Wheel::encode(arrows, 2, 0, 0).unwrap(), b"\x1b[A\x1b[A");
        assert_eq!(
            Wheel::encode(arrows | TermMode::APP_CURSOR, -1, 0, 0).unwrap(),
            b"\x1bOB"
        );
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
