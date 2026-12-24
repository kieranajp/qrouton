use crate::{
    input::{self, Key},
    session::{Action, State, View},
    terminal::Target,
    window::Workbench,
};
use alacritty_terminal::grid::Scroll;
use gpui::{ClipboardItem, Context, KeyDownEvent, Keystroke, Pixels, Point, Window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Terminal(Target),
    Document(String),
    Search(Option<String>),
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    epoch: u64,
    selection: u64,
    slug: String,
    pub destination: Destination,
}

impl Address {
    pub fn new(view: &View, destination: Destination) -> Self {
        Self {
            epoch: view.epoch,
            selection: view.selection,
            slug: view.chrome.slug.clone(),
            destination,
        }
    }
    fn current_session(&self, view: &View) -> bool {
        matches!(view.status, State::Connected)
            && self.epoch == view.epoch
            && self.selection == view.selection
            && self.slug == view.chrome.slug
    }
    pub fn valid(&self, view: &View) -> bool {
        self.current_session(view)
            && match &self.destination {
                Destination::Terminal(target) => {
                    view.current().is_some_and(|p| p.target == *target)
                }
                Destination::Document(id) => view.documents.contains_key(id),
                Destination::Search(_) => true,
                Destination::Blocked => false,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditCommand {
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    SelectAll,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shortcut {
    Switch,
    Find,
    Edit(EditCommand),
}
pub fn shortcut(stroke: &Keystroke, terminal: bool, mac: bool) -> Option<Shortcut> {
    let m = stroke.modifiers;
    if m.alt || m.platform != mac || m.control == mac {
        return None;
    }
    if !mac && terminal && !m.shift {
        return None;
    }
    let edit = match stroke.key.as_str() {
        "k" => return Some(Shortcut::Switch),
        "f" => return Some(Shortcut::Find),
        "c" => EditCommand::Copy,
        "v" => EditCommand::Paste,
        "a" if !terminal => EditCommand::SelectAll,
        "x" if !terminal => EditCommand::Cut,
        "z" if !terminal => {
            if m.shift {
                EditCommand::Redo
            } else {
                EditCommand::Undo
            }
        }
        _ => return None,
    };
    Some(Shortcut::Edit(edit))
}

pub(crate) enum Popup {
    Edit(Point<Pixels>, Address),
    Tabs(String),
    Docs,
    App,
}
impl Workbench {
    pub fn address(&self) -> Address {
        let destination = if self.confirm.is_some() || self.switching.is_some() {
            Destination::Blocked
        } else if self.searching() {
            Destination::Search(self.finding.clone())
        } else if let Some(id) = &self.reading {
            Destination::Document(id.clone())
        } else if let Some(pane) = self.view.current() {
            Destination::Terminal(pane.target.clone())
        } else {
            Destination::Blocked
        };
        Address::new(&self.view, destination)
    }
    pub(crate) fn edit_menu(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.field.composing() {
            self.popup = Some(Popup::Edit(point, self.address()));
            cx.notify();
        }
    }
    pub(crate) fn writable(&self) -> Option<Target> {
        if self.popup.is_some() || !matches!(self.view.status, State::Connected) {
            return None;
        }
        match self.address().destination {
            Destination::Terminal(target) if self.view.current()?.writable() => Some(target),
            _ => None,
        }
    }
    pub(crate) fn write(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if let Some(target) = self.writable() {
            self.view
                .current()
                .unwrap()
                .screen
                .lock()
                .unwrap()
                .scroll(Scroll::Bottom);
            self.dispatch(Action::Write(target, bytes), cx);
        }
    }
    pub(crate) fn copy_document(&self, id: &str, cx: &mut Context<Self>) {
        if let Some(reader) = self.readers.get(id)
            && let Some(doc) = self.view.documents.get(id)
        {
            let text = if reader.selected().is_empty() {
                doc.text.as_str()
            } else {
                reader.selected()
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }
    pub fn paste_text(&mut self, at: &Address, text: &str, cx: &mut Context<Self>) {
        if !at.valid(&self.view)
            || *at != self.address()
            || self.field.composing()
            || !self.composition.marked.is_empty()
        {
            return;
        }
        match at.destination {
            Destination::Search(_) => {
                self.field.insert(None, text, false, None);
                self.changed(cx);
            }
            Destination::Terminal(_) if self.writable().is_some() => {
                let mode = *self
                    .view
                    .current()
                    .unwrap()
                    .screen
                    .lock()
                    .unwrap()
                    .term
                    .mode();
                self.write(input::paste(text, mode), cx)
            }
            _ => (),
        }
    }
    pub(crate) fn can_edit(&self, at: &Address, cmd: EditCommand) -> bool {
        if self.field.composing() || !self.composition.marked.is_empty() {
            return false;
        }
        if let Destination::Terminal(target) = &at.destination {
            if cmd == EditCommand::Copy {
                return at.current_session(&self.view)
                    && self.view.panes.iter().any(|pane| pane.target == *target);
            }
            if !self.view.current().is_some_and(|pane| pane.writable()) {
                return false;
            }
        }
        at.valid(&self.view) && *at == self.address()
    }
    pub(crate) fn edit(&mut self, at: &Address, cmd: EditCommand, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
        if !self.can_edit(at, cmd) {
            return;
        }
        if cmd == EditCommand::Paste {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.paste_text(at, &text, cx);
            }
            return;
        }
        match &at.destination {
            Destination::Search(_) => {
                match cmd {
                    EditCommand::Copy | EditCommand::Cut => {
                        if !self.field.selected().is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                self.field.selected().to_owned(),
                            ));
                            if cmd == EditCommand::Cut {
                                self.field.insert(None, "", false, None)
                            }
                        }
                    }
                    EditCommand::SelectAll => self.field.select_all(),
                    EditCommand::Undo | EditCommand::Redo => {
                        self.field.undo(cmd == EditCommand::Redo)
                    }
                    _ => (),
                }
                self.changed(cx)
            }
            Destination::Document(id) => {
                if let Some(reader) = self.readers.get_mut(id) {
                    if cmd == EditCommand::SelectAll {
                        reader.select_all();
                    }
                    if cmd == EditCommand::Copy && !reader.selected().is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            reader.selected().to_owned(),
                        ));
                    }
                }
            }
            Destination::Terminal(target) if cmd == EditCommand::Copy => {
                if let Some(text) = self
                    .view
                    .panes
                    .iter()
                    .find(|p| p.target == *target)
                    .unwrap()
                    .screen
                    .lock()
                    .unwrap()
                    .term
                    .selection_to_string()
                    .filter(|s| !s.is_empty())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            _ => (),
        }
    }
    pub fn open_find(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.visible_document(id)
            && !self.switcher
            && self.composition.marked.is_empty()
            && !self.field.composing()
        {
            self.dismiss(cx);
            self.finding = Some(id.into());
            cx.notify();
        }
    }
    pub(crate) fn search(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(reader) = self
            .finding
            .as_ref()
            .and_then(|id| self.readers.get_mut(id))
        {
            reader.find(self.field.text(), step);
        }
        cx.notify();
    }
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        if self.switcher {
            self.choice = 0;
            self.results.scroll_to_item(0);
        }
        self.search(0, cx);
    }
    pub(crate) fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.discarded_preedit {
            if e.keystroke.key == "escape" {
                self.discarded_preedit = false;
                cx.notify();
            } else if e.keystroke.key_char.is_some() {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if e.prefer_character_input || self.field.composing() || !self.composition.marked.is_empty()
        {
            return;
        }
        let stroke = &e.keystroke;
        let key = stroke.key.as_str();
        let at = self.address();
        let terminal = matches!(at.destination, Destination::Terminal(_));
        if self.popup.take().is_some() {
            cx.notify();
        } else if self.confirm.is_some() {
            if matches!(key, "escape" | "enter") {
                self.confirm = None;
                cx.notify();
            }
        } else if !matches!(self.view.status, State::Connected) {
            if matches!(self.view.status, State::Loading) {
                self.warning = Some(crate::strings::LOADING_INPUT.into());
                cx.notify();
            }
        } else if let Some(command) = shortcut(stroke, terminal, cfg!(target_os = "macos")) {
            match command {
                Shortcut::Switch if !self.switcher => self.open_switcher(cx),
                Shortcut::Find if !self.switcher => {
                    if let Some(id) = self
                        .reading
                        .clone()
                        .or_else(|| self.view.selected_tab().map(str::to_owned))
                    {
                        self.open_find(&id, cx);
                    }
                }
                Shortcut::Edit(cmd) => self.edit(&at, cmd, cx),
                _ => (),
            }
        } else if self.searching() {
            match key {
                "escape" => self.dismiss(cx),
                "tab" | "up" | "down" if self.switcher => self.move_choice(
                    if key == "up" || stroke.modifiers.shift {
                        -1
                    } else {
                        1
                    },
                    cx,
                ),
                "enter" if self.switcher => self.pick(cx),
                "enter" | "down" | "up" => self.search(
                    if key == "up" || stroke.modifiers.shift {
                        -1
                    } else {
                        1
                    },
                    cx,
                ),
                "tab" => (),
                _ if self.field.edit_key(key, stroke.modifiers.shift) => self.changed(cx),
                _ => return,
            }
        } else if let Some(id) = &self.reading {
            if key == "escape" {
                self.reading = None;
            } else if let Some(reader) = self.readers.get_mut(id) {
                match key {
                    "pageup" => reader.page(-1.),
                    "pagedown" => reader.page(1.),
                    _ => (),
                }
            }
            cx.notify();
        } else if let Some(pane) = self.view.current() {
            let mode = *pane.screen.lock().unwrap().term.mode();
            match input::key(stroke, mode, cfg!(target_os = "macos")) {
                Key::Text => return,
                Key::Bytes(bytes) => self.write(bytes, cx),
                _ => (),
            }
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}
