use crate::{
    field::Editor,
    input::{self, Key},
    session::{Action, Choice, State, View},
    terminal::Target,
    ui::{self, Control},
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
    editor_generation: Option<u64>,
    pub destination: Destination,
}

impl Address {
    pub fn new(view: &View, destination: Destination) -> Self {
        Self {
            epoch: view.epoch,
            selection: view.selection,
            slug: view.chrome.slug.clone(),
            editor_generation: None,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    Workbench,
    Menu,
    Switcher,
    Confirm,
}

pub(crate) enum Copied {
    Document(String),
    Link(String),
}

#[derive(Clone)]
pub(crate) enum Intent {
    Switch,
    Choose(String),
    Retry,
    Fallback,
    Quit,
    AppMenu,
    Documents,
    TabMenu(String),
    Edit(Address, EditCommand),
    Select(String),
    Close(String),
    Stop(String),
    Keep,
    Move(String, i32),
    NewShell,
    Take(Target),
    Release(Target),
    Brief,
    Open(String),
    Find(String),
    Compare(String),
    Copy(String),
    CopyLink(String),
    Patch(String),
    Search(String, isize),
    EndFind(String),
}

impl Workbench {
    pub(crate) fn layer(&self) -> Layer {
        if self.popup.is_some() {
            Layer::Menu
        } else if self.confirm.is_some() {
            Layer::Confirm
        } else if self.editor.switcher().is_some() {
            Layer::Switcher
        } else {
            Layer::Workbench
        }
    }
    pub(crate) fn bind(
        &self,
        control: Control,
        intent: Intent,
        cx: &mut Context<Self>,
    ) -> ui::Action {
        self.bind_in(Layer::Workbench, control, intent, cx)
    }
    pub(crate) fn bind_in(
        &self,
        layer: Layer,
        control: Control,
        intent: Intent,
        cx: &Context<Self>,
    ) -> ui::Action {
        if self.switching.is_some() || self.layer() != layer {
            return control.inert();
        }
        if !self.enabled(&intent) {
            return control.disabled();
        }
        let generation = matches!(intent, Intent::Search(..) | Intent::EndFind(_))
            .then_some(self.editor_generation);
        let epoch = self.view.epoch;
        let selection = self.view.selection;
        let slug = self.view.chrome.slug.clone();
        let scroll = match (&layer, &intent) {
            (Layer::Menu, _) => Some(&self.menu_scroll),
            (Layer::Workbench, Intent::Brief | Intent::Open(_)) => Some(&self.overview_scroll),
            _ => None,
        };
        let action = control.on_activate(cx.listener(
            move |this, event: &gpui::ClickEvent, window, cx| {
                if this.layer() == layer
                    && generation.is_none_or(|n| n == this.editor_generation)
                    && this.view.epoch == epoch
                    && this.view.selection == selection
                    && this.view.chrome.slug == slug
                {
                    if layer == Layer::Confirm
                        && (matches!(intent, Intent::Keep) || ui::safe_enter(event))
                    {
                        this.keep_open(window, cx);
                        return;
                    }
                    let origin = if layer == Layer::Workbench
                        && matches!(intent, Intent::Close(_))
                        && event.is_keyboard()
                    {
                        window.focused(cx)
                    } else {
                        None
                    };
                    this.focus.focus(window, cx);
                    this.navigating = false;
                    this.run(intent.clone(), cx);
                    if let Some(dialog) = &mut this.confirm {
                        dialog.origin = origin;
                        dialog.keep.focus(window, cx);
                    }
                }
            },
        ));
        if let Some(handle) = scroll {
            action.reveal(handle)
        } else {
            action
        }
    }
    pub(crate) fn keep_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let origin = self
            .confirm
            .as_ref()
            .and_then(|dialog| dialog.origin.clone());
        self.run(Intent::Keep, cx);
        self.navigating = origin.is_some();
        origin.as_ref().unwrap_or(&self.focus).focus(window, cx);
    }
    fn enabled(&self, intent: &Intent) -> bool {
        use Intent::*;
        match intent {
            Retry => matches!(self.view.status, State::Error(_)),
            Quit | Fallback | AppMenu => true,
            _ if !matches!(self.view.status, State::Connected) => false,
            Edit(at, cmd) => self.can_edit(at, *cmd),
            Search(id, _) => self.workspace.has_matches(id),
            _ => true,
        }
    }
    fn available(&self, intent: &Intent) -> bool {
        use Intent::*;
        let view = &self.view;
        if !self.enabled(intent) {
            return false;
        }
        match intent {
            Take(t) | Release(t) => view.current().is_some_and(|p| {
                p.ready() && p.target == *t && p.writable() == matches!(intent, Release(_))
            }),
            Choose(slug) => match self.editor.switcher() {
                Some(model) => model.contains(slug, &view.chrome.sessions),
                None => slug.is_empty() || view.chrome.sessions.iter().any(|s| &s.slug == slug),
            },
            Select(id) | TabMenu(id) => view.surfaces.tabs.iter().any(|t| t.id == *id),
            Close(id) => view.can_close(id),
            Stop(id) => self
                .confirm
                .as_ref()
                .is_some_and(|dialog| dialog.id == *id && dialog.valid(view)),
            Move(id, to) => {
                view.can_close(id) && *to > 0 && (*to as usize) < view.surfaces.tabs.len()
            }
            Open(path) => view.has_document(path),
            CopyLink(url) => self.brief.has_link(url),
            Compare(id) | Copy(id) | Find(id) => self.visible_document(id),
            Patch(id) => self.can_toggle_patch(id),
            Search(id, _) | EndFind(id) => {
                self.editor.finding() == Some(id) && self.visible_document(id)
            }
            _ => true,
        }
    }
    pub(crate) fn run(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if self.switching.is_some()
            || !self.available(&intent)
            || self.discarded_preedit
            || self.composing()
        {
            return;
        }
        use Intent::*;
        match intent {
            Switch => self.open_switcher(cx),
            Choose(slug) => self.choose(slug, cx),
            Retry => {
                self.commands
                    .choices
                    .send_replace(Choice::next(&mut self.view, None));
            }
            Fallback => self.fallback(cx),
            Quit => cx.quit(),
            AppMenu => self.popup = Some(Popup::App),
            Documents => self.popup = Some(Popup::Docs),
            TabMenu(id) => {
                self.menu_scroll = Default::default();
                self.popup = Some(Popup::Tabs(id));
            }
            Edit(at, cmd) => self.edit(&at, cmd, cx),
            Select(id) => {
                self.dismiss(cx);
                self.workspace.blur();
                self.dispatch(Action::Select(id), cx);
            }
            NewShell => {
                self.dismiss(cx);
                self.workspace.blur();
                self.dispatch(Action::NewShell, cx);
            }
            Close(id) => self.close_tab(&id, cx),
            Stop(id) => {
                self.confirm = None;
                self.dispatch(Action::Close(id), cx);
            }
            Keep => self.confirm = None,
            Move(id, to) => {
                self.popup = None;
                self.dispatch(Action::Reorder(id, to), cx);
            }
            Take(t) => self.dispatch(Action::TakeControl(t), cx),
            Release(t) => self.dispatch(Action::Release(t), cx),
            Brief => self.brief_closed = !self.brief_closed,
            Open(path) => {
                self.popup = None;
                self.dispatch(Action::OpenDocument(path, None), cx);
            }
            Find(id) => self.open_find(&id, cx),
            Compare(id) => self.compare(&id, cx),
            Copy(id) => {
                if let Some(text) = self.workspace.copy(&id, true) {
                    self.copy_with_feedback(text.to_owned(), Copied::Document(id), cx);
                }
            }
            CopyLink(url) => {
                self.popup = None;
                self.copy_with_feedback(url.clone(), Copied::Link(url), cx);
            }
            Patch(id) => self.workspace.toggle_patch(&id),
            Search(_, step) => self.search(step, cx),
            EndFind(_) => self.dismiss(cx),
        }
        cx.notify();
    }

    pub fn address(&self) -> Address {
        let destination = if self.confirm.is_some() || self.switching.is_some() {
            Destination::Blocked
        } else if self.searching() {
            Destination::Search(self.editor.finding().map(str::to_owned))
        } else if let Some(id) = self.workspace.reading() {
            Destination::Document(id.to_owned())
        } else if let Some(pane) = self.view.current() {
            Destination::Terminal(pane.target.clone())
        } else {
            Destination::Blocked
        };
        let mut at = Address::new(&self.view, destination);
        if matches!(at.destination, Destination::Search(_)) {
            at.editor_generation = Some(self.editor_generation);
        }
        at
    }
    pub(crate) fn edit_menu(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if self.switching.is_none() && !self.composing() {
            self.popup = Some(Popup::Edit(point, self.address()));
            cx.notify();
        }
    }
    pub(crate) fn writable(&self) -> Option<Target> {
        if self.navigating || self.popup.is_some() || !matches!(self.view.status, State::Connected)
        {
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
    fn copy_with_feedback(&mut self, text: String, target: Copied, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some((
            target,
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ui::FEEDBACK_DURATION).await;
                let _ = this.update(cx, |this, cx| {
                    this.copied = None;
                    cx.notify();
                });
            }),
        ));
    }
    pub fn paste_text(&mut self, at: &Address, text: &str, cx: &mut Context<Self>) {
        if self.navigating
            || self.popup.is_some()
            || !at.valid(&self.view)
            || *at != self.address()
            || self.composing()
        {
            return;
        }
        match at.destination {
            Destination::Search(_) => {
                if let Some(field) = self.editor.field_mut() {
                    field.insert(None, text, false, None);
                }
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
        if self.composing() {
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
                let Some(field) = self.editor.field_mut() else {
                    return;
                };
                match cmd {
                    EditCommand::Copy | EditCommand::Cut => {
                        if !field.selected().is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                field.selected().to_owned(),
                            ));
                            if cmd == EditCommand::Cut {
                                field.insert(None, "", false, None)
                            }
                        }
                    }
                    EditCommand::SelectAll => field.select_all(),
                    EditCommand::Undo | EditCommand::Redo => field.undo(cmd == EditCommand::Redo),
                    _ => (),
                }
                self.changed(cx)
            }
            Destination::Document(id) => {
                if cmd == EditCommand::SelectAll {
                    self.workspace.select_all(id);
                }
                if cmd == EditCommand::Copy
                    && let Some(text) = self.workspace.copy(id, false)
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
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
            && self.editor.switcher().is_none()
            && !self.composing()
            && self.editor.finding() != Some(id)
        {
            self.transition(
                Editor::Find {
                    document: id.into(),
                    field: Default::default(),
                },
                cx,
            );
        }
    }
    fn search(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Editor::Find { field, document } = &self.editor {
            self.workspace.find(document, field.text(), step);
        }
        cx.notify();
    }
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        if let Editor::Switcher { model, field } = &mut self.editor {
            model.filter(
                field.text(),
                &self.view.chrome.sessions,
                &self.view.chrome.slug,
                &self.recent_sessions,
            );
        }
        self.search(0, cx);
    }
    pub(crate) fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.switching.is_some() {
            if e.keystroke.key == "enter" {
                self.held_control = Some(e.keystroke.key.clone());
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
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
        if e.prefer_character_input || self.composing() {
            return;
        }
        let stroke = &e.keystroke;
        let key = stroke.key.as_str();
        let at = self.address();
        let terminal = matches!(at.destination, Destination::Terminal(_));
        let control = !self.focus.is_focused(window);
        if matches!(key, "enter" | "space") {
            if e.is_held && self.held_control.as_deref() == Some(key) {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            self.held_control = (control || key == "enter" && self.editor.switcher().is_some())
                .then(|| key.to_owned());
        }
        let shortcut = shortcut(stroke, terminal && !control, cfg!(target_os = "macos"));
        let traversal = key == "f6"
            || key == "tab" && (control || !terminal || self.layer() != Layer::Workbench);
        if self.popup.is_none()
            && let Editor::Switcher { model, .. } = &mut self.editor
            && matches!(key, "tab" | "up" | "down")
        {
            model.advance(
                if key == "up" || stroke.modifiers.shift {
                    -1
                } else {
                    1
                },
                &self.view.chrome.sessions,
            );
            cx.notify();
        } else if traversal && self.layer() != Layer::Switcher {
            if stroke.modifiers.shift {
                window.focus_prev(cx)
            } else {
                window.focus_next(cx)
            }
            self.navigating = !self.focus.is_focused(window);
            cx.notify();
        } else if key == "escape" && self.layer() == Layer::Confirm {
            self.keep_open(window, cx);
        } else if key == "escape" && (control || self.popup.is_some()) {
            self.focus.focus(window, cx);
            self.navigating = false;
            self.popup = None;
            cx.notify();
        } else if control
            && (self.layer() != Layer::Workbench
                || !matches!(shortcut, Some(Shortcut::Switch | Shortcut::Find)))
        {
            // GPUI pairs Enter or Space with key-up to emit one click.
        } else if self.popup.take().is_some() {
            cx.notify();
        } else if self.confirm.is_some() {
            if key == "enter" {
                self.keep_open(window, cx);
            }
        } else if !matches!(self.view.status, State::Connected) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        } else if let Some(command) = shortcut {
            if control {
                self.focus.focus(window, cx);
                self.navigating = false;
            }
            match command {
                Shortcut::Switch if self.editor.switcher().is_none() => {
                    self.run(Intent::Switch, cx)
                }
                Shortcut::Find if self.editor.switcher().is_none() => {
                    if let Some(id) = self
                        .editor
                        .finding()
                        .or_else(|| self.workspace.reading())
                        .or_else(|| self.view.selected_tab())
                        .map(str::to_owned)
                    {
                        self.run(Intent::Find(id), cx);
                    }
                }
                Shortcut::Edit(cmd) => self.run(Intent::Edit(at, cmd), cx),
                _ => (),
            }
        } else if self.searching() {
            match key {
                "escape" => self.dismiss(cx),
                "enter" if self.editor.switcher().is_some() => {
                    if let Some(slug) = self.selected_session() {
                        self.run(Intent::Choose(slug.into()), cx);
                    }
                }
                "enter" | "down" | "up" => {
                    if let Some(id) = self.editor.finding() {
                        let step = if key == "up" || stroke.modifiers.shift {
                            -1
                        } else {
                            1
                        };
                        self.run(Intent::Search(id.to_owned(), step), cx);
                    }
                }
                _ if self
                    .editor
                    .field_mut()
                    .is_some_and(|field| field.edit_key(key, stroke.modifiers.shift)) =>
                {
                    self.changed(cx)
                }
                _ => return,
            }
        } else if self.workspace.reading().is_some() {
            match key {
                "escape" => self.workspace.blur(),
                "pageup" => self.workspace.page(-1.),
                "pagedown" => self.workspace.page(1.),
                _ => (),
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
