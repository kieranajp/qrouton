use crate::{
    commands::{EditCommand, Shortcut},
    session::Zoom,
};
use gpui::{Keystroke, Modifiers};

impl Shortcut {
    fn binding(self, terminal: bool, mac: bool) -> Option<(&'static str, Modifiers)> {
        use EditCommand::*;
        use Shortcut::*;
        let mut modifiers = Modifiers {
            platform: mac,
            control: !mac,
            ..Default::default()
        };
        let key = match self {
            Switch => "k",
            Find => "f",
            Edit(Copy) => "c",
            Edit(Paste) => "v",
            Edit(_) if terminal => return None,
            Edit(SelectAll) => "a",
            Edit(Cut) => "x",
            Edit(Undo) => "z",
            Edit(Redo) => {
                modifiers.shift = true;
                "z"
            }
            Settings => ",",
            Minimize if mac => "m",
            CloseWindow if mac => "w",
            Scale(Zoom::In) => "=",
            Scale(Zoom::Out) => "-",
            Scale(Zoom::Reset) => "0",
            FullScreen if mac => {
                modifiers.control = true;
                "f"
            }
            FullScreen => return Some(("f11", Modifiers::default())),
            Quit => "q",
            _ => return None,
        };
        if !mac && terminal && matches!(self, Switch | Find | Edit(_) | Quit) {
            modifiers.shift = true;
        }
        Some((key, modifiers))
    }

    pub(crate) fn hint(self, terminal: bool, mac: bool) -> String {
        let Some((key, m)) = self.binding(terminal, mac) else {
            return String::new();
        };
        let mut hint = String::new();
        if m.control {
            hint.push_str(if mac { "⌃" } else { "Ctrl+" });
        }
        if m.shift {
            hint.push_str(if mac { "⇧" } else { "Shift+" });
        }
        if m.platform {
            hint.push('⌘');
        }
        hint.push_str(&key.to_ascii_uppercase());
        hint
    }

    pub(crate) fn mac_key(self) -> Option<String> {
        let (key, m) = self.binding(false, true)?;
        Some(format!(
            "{}{}cmd-{key}",
            if m.control { "ctrl-" } else { "" },
            if m.shift { "shift-" } else { "" }
        ))
    }
}

pub fn shortcut(stroke: &Keystroke, terminal: bool, mac: bool) -> Option<Shortcut> {
    if !stroke.modifiers.control && !stroke.modifiers.platform && stroke.key != "f11" {
        return None;
    }
    let mut modifiers = stroke.modifiers;
    if !mac && !terminal && matches!(stroke.key.as_str(), "k" | "f") {
        modifiers.shift = false;
    }
    let key = match stroke.key.as_str() {
        "+" | "=" => {
            modifiers.shift = false;
            "="
        }
        key => key,
    };
    crate::platform::ACTIONS.iter().find_map(|&(command, _)| {
        (command.binding(terminal, mac) == Some((key, modifiers))).then_some(command)
    })
}
