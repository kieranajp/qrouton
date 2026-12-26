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
    let bytes = match key {
        "enter" if m.shift => b"\x1b[200~\n\x1b[201~".as_slice(),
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
            let prefix = if mode.contains(TermMode::APP_CURSOR) {
                b'O'
            } else {
                b'['
            };
            return Key::Bytes(vec![27, prefix, suffix]);
        }
        _ if m.alt && !mac && key.len() == 1 => return Key::Bytes(vec![27, key.as_bytes()[0]]),
        _ => return Key::Text,
    };
    Key::Bytes(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn app_shortcuts_do_not_swallow_linux_control_keys_or_submit_shift_enter() {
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
        assert_eq!(
            stroke("shift-enter"),
            Key::Bytes(b"\x1b[200~\n\x1b[201~".to_vec())
        );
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
