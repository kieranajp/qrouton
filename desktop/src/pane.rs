use crate::{
    commands::{Intent, Layer, Popup},
    document::Op,
    field::Editor,
    markdown::Page,
    session::{Action, View},
    ui::{self, Control, TabIcon},
    window::{DrawCounts, Workbench},
};
use gpui::{App, Context, EventEmitter, FocusHandle, MouseDownEvent, Pixels, Point, Window};
use qrouton_rpc::v1::ViewportReport;
use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc};

pub(crate) type Sink = Rc<dyn Fn(Event, &mut Window, &mut App)>;

/// Emits as the pane. It updates the pane, so code already inside the pane must emit directly.
pub(crate) fn sink<T: EventEmitter<Event>>(cx: &Context<T>) -> Sink {
    let pane = cx.weak_entity();
    Rc::new(move |event, _, cx| {
        let _ = pane.update(cx, |_, cx| cx.emit(event));
    })
}

/// Redraws a pane after a push. GPUI ignores a notify made while the window is `drawing`. A new
/// width also moves the pane's bounds, so a push that only `resized` it already redraws it.
pub(crate) fn redraw<T: 'static>(drawing: bool, resized: bool, cx: &mut Context<T>) {
    if !drawing {
        cx.notify();
    } else if !resized {
        let pane = cx.entity_id();
        cx.defer(move |cx| cx.notify(pane));
    }
}

/// Window-wide values a control was drawn against.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Stamp {
    epoch: u64,
    selection: u64,
    slug: String,
}

impl Stamp {
    pub fn new(view: &View) -> Self {
        Self {
            epoch: view.epoch,
            selection: view.selection,
            slug: view.chrome.slug.clone(),
        }
    }
}

pub(crate) struct Drawn {
    pub stamp: Stamp,
    pub editor: Option<u64>,
    /// The dialog, and which of its questions was on screen.
    pub dialog: Option<(FocusHandle, u64)>,
}

/// Pushed to each pane so that it can bind the controls it draws.
#[derive(Clone)]
pub(crate) struct Controls {
    pub stamp: Stamp,
    pub editor: Option<u64>,
    pub top: bool,
    pub switching: bool,
    /// GPUI keeps a cached view when only the scale changes, so the pane must compare it.
    pub scale: f32,
    pub sink: Sink,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            stamp: Default::default(),
            editor: None,
            top: false,
            switching: false,
            scale: 1.,
            sink: Rc::new(|_, _, _| ()),
        }
    }
}

impl PartialEq for Controls {
    fn eq(&self, other: &Self) -> bool {
        self.stamp == other.stamp
            && self.editor == other.editor
            && self.top == other.top
            && self.switching == other.switching
            && self.scale == other.scale
    }
}

impl Controls {
    pub fn bind(&self, control: Control, intent: Intent, enabled: bool) -> ui::Action {
        if self.switching || !self.top {
            return control.inert();
        }
        if !enabled {
            return control.disabled();
        }
        let stamp = self.stamp.clone();
        let editor = self.editor.filter(|_| intent.edits());
        let sink = self.sink.clone();
        // The first click of two can move another to-do's box under the second.
        let once = matches!(intent, Intent::Review(_, _, Op::Tick(..)));
        control.on_pane().on_activate(move |event, window, cx| {
            if once && event.click_count() > 1 {
                return;
            }
            let press = Event::Press {
                stamp: stamp.clone(),
                editor,
                intent: intent.clone(),
                keyboard: event.is_keyboard(),
            };
            sink(press, window, cx)
        })
    }
}

pub(crate) enum Event {
    Press {
        stamp: Stamp,
        editor: Option<u64>,
        intent: Intent,
        keyboard: bool,
    },
    Menu {
        stamp: Stamp,
        at: Point<Pixels>,
        on: MenuTarget,
    },
    /// A click on a link, which leaves focus where it is.
    Link {
        stamp: Stamp,
        page: Page,
        intent: Intent,
    },
    /// A press on a document's text.
    Select {
        stamp: Stamp,
        id: String,
        gesture: Gesture,
    },
    /// A press on a note that is not open yet. `text` is what it showed.
    Note {
        stamp: Stamp,
        id: String,
        hash: String,
        text: String,
        press: MouseDownEvent,
        /// The text position under the press.
        position: usize,
    },
    /// The pointer in the open field, with the editor generation it was drawn for.
    Field(Option<u64>, FieldInput),
    /// The lines of a document that were just painted.
    Viewport(String, ViewportReport),
}

pub(crate) enum Gesture {
    /// Starts a selection at this source range.
    Drag(Range<usize>),
    Menu(Point<Pixels>),
}

/// Carries points because the live text can be newer than the drawn text.
pub(crate) enum FieldInput {
    Press(MouseDownEvent),
    Drag(Point<Pixels>),
}

pub(crate) enum MenuTarget {
    /// The file that was pressed, by its place in the gallery.
    Gallery(i32),
    /// A document's path, at the top of the reader.
    Header(String),
    Image(Page, i32),
    /// The open Find or note field.
    Field,
    /// A link's address, and the document it opens if the session lists one.
    Link(Page, String, Option<String>),
}

/// The documents a link can open, with their icons.
#[derive(Default, PartialEq)]
pub(crate) struct LinkTargets(HashMap<String, TabIcon>);

impl LinkTargets {
    pub fn new(view: &View) -> Self {
        let mut targets = HashMap::new();
        for doc in view.document_entries() {
            targets
                .entry(doc.path.clone())
                .or_insert_with(|| TabIcon::document(&doc.kind, &doc.id));
        }
        for doc in &view.chrome.todo_documents {
            targets
                .entry(doc.path.clone())
                .or_insert_with(|| TabIcon::document("todo", ""));
        }
        Self(targets)
    }
    pub fn has(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    pub fn icon(&self, path: &str) -> TabIcon {
        self.0[path].clone()
    }
}

#[derive(Clone, Default)]
pub(crate) struct Draws(Rc<Cell<DrawCounts>>);

impl Draws {
    pub fn get(&self) -> DrawCounts {
        self.0.get()
    }
    pub fn count(&self, count: impl FnOnce(&mut DrawCounts)) {
        let mut draws = self.0.get();
        count(&mut draws);
        self.0.set(draws);
    }
}

impl Workbench {
    pub(crate) fn on_pane(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Press {
                stamp,
                editor,
                intent,
                keyboard,
            } => {
                let drawn = Drawn {
                    stamp: stamp.clone(),
                    editor: *editor,
                    dialog: None,
                };
                self.press(
                    Layer::Workbench,
                    &drawn,
                    intent.clone(),
                    *keyboard,
                    window,
                    cx,
                );
            }
            Event::Menu { stamp, at, on } => {
                let composing = self.composing() && !matches!(on, MenuTarget::Image(..));
                let live = self.layer() == Layer::Workbench
                    && !composing
                    && *stamp == Stamp::new(&self.view);
                let popup = match on {
                    MenuTarget::Gallery(index) => {
                        Some(Popup::Gallery(self.gallery.read(cx).generation(), *index))
                    }
                    MenuTarget::Header(id) => self.visible_document(id).then(|| Popup::Header {
                        id: id.clone(),
                        split: self.comparing(),
                    }),
                    MenuTarget::Image(page, line) => self
                        .shows_page(page, cx)
                        .then(|| Popup::Image(page.clone(), *line)),
                    MenuTarget::Field => {
                        self.focus.focus(window, cx);
                        if live {
                            self.edit_menu(*at, cx);
                        }
                        return;
                    }
                    MenuTarget::Link(page, url, path) => self
                        .shows_page(page, cx)
                        .then(|| Popup::Link(page.clone(), url.clone(), path.clone())),
                };
                if let Some(popup) = popup.filter(|_| live) {
                    self.context_menu(*at, popup, window, cx);
                } else {
                    // The pane held back the focus change GPUI makes on a mouse press.
                    self.focus.focus(window, cx);
                }
            }
            Event::Link {
                stamp,
                page,
                intent,
            } => {
                if self.layer() == Layer::Workbench
                    && *stamp == Stamp::new(&self.view)
                    && self.shows_page(page, cx)
                {
                    self.run(intent.clone(), window, cx);
                    if let (Page::Document(id, _), Intent::OpenLink(..)) = (page, intent) {
                        self.return_keyboard(id, window, cx);
                    }
                }
            }
            Event::Select { stamp, id, gesture } => {
                let before = (self.keyboard.clone(), window.focused(cx));
                self.before_press = None;
                self.focus.focus(window, cx);
                if self.composing()
                    || !self.visible_document(id)
                    || *stamp != Stamp::new(&self.view)
                {
                    return;
                }
                self.dismiss(cx);
                self.read_document(id, cx);
                match gesture {
                    Gesture::Drag(edge) => {
                        self.before_press = Some(before);
                        self.reader.update(cx, |pane, cx| {
                            pane.change(cx, |ws| ws.begin_drag(id, edge.clone()))
                        })
                    }
                    Gesture::Menu(at) => self.edit_menu(*at, cx),
                }
            }
            Event::Note {
                stamp,
                id,
                hash,
                text,
                press,
                position,
            } => {
                if self.layer() != Layer::Workbench
                    || self.composing()
                    || *stamp != Stamp::new(&self.view)
                    || !self.review_enabled(id, hash, &Op::Note, cx)
                {
                    return;
                }
                self.focus.focus(window, cx);
                self.navigating = false;
                let open = Intent::Review(id.clone(), hash.clone(), Op::Note);
                self.run(open, window, cx);
                if let Editor::Note { field, .. } = &mut self.editor
                    && field.text() == text
                {
                    field.press(press, *position);
                }
            }
            Event::Field(editor, input) => {
                let live = *editor == Some(self.editor_generation);
                if let FieldInput::Press(_) = input {
                    self.focus.focus(window, cx);
                    self.navigating = false;
                }
                let Some(field) = self.editable_field().filter(|_| live) else {
                    return;
                };
                match input {
                    FieldInput::Press(press) => {
                        field.press(press, field.field.position(press.position))
                    }
                    FieldInput::Drag(at) if field.field.dragging => {
                        field.field.move_to(field.field.position(*at), true)
                    }
                    FieldInput::Drag(_) => return,
                }
                cx.notify();
            }
            Event::Viewport(id, report) => {
                let action = Action::Viewport(id.clone(), report.clone());
                if !self.commands.send(&self.view, action) {
                    self.reader
                        .update(cx, |pane, _| pane.workspace.refuse_report());
                }
            }
        }
    }
}
