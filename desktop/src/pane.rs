use crate::{
    commands::{Intent, Layer, Popup},
    session::View,
    ui::{self, Control},
    window::{DrawCounts, Workbench},
};
use gpui::{App, Context, EventEmitter, FocusHandle, Pixels, Point, Window};
use std::{cell::Cell, rc::Rc};

pub(crate) type Sink = Rc<dyn Fn(Event, &mut Window, &mut App)>;

/// Emits as the pane. It updates the pane, so code already inside the pane must emit directly.
pub(crate) fn sink<T: EventEmitter<Event>>(cx: &Context<T>) -> Sink {
    let pane = cx.weak_entity();
    Rc::new(move |event, _, cx| {
        let _ = pane.update(cx, |_, cx| cx.emit(event));
    })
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
    pub dialog: Option<FocusHandle>,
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
        control.on_activate(move |event, window, cx| {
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
}

pub(crate) enum MenuTarget {
    Gallery,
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
                if self.layer() != Layer::Workbench
                    || self.composing()
                    || *stamp != Stamp::new(&self.view)
                {
                    // The pane held back the focus change GPUI makes on a mouse press.
                    self.focus.focus(window, cx);
                    return;
                }
                let popup = match on {
                    MenuTarget::Gallery => Popup::Gallery(self.gallery.read(cx).generation()),
                };
                self.context_menu(*at, popup, window, cx);
            }
        }
    }
}
