use super::{
    Op, Slides, Tab,
    deck::{self, Deck},
    draw::COPY,
    layout::SlideLayout,
    notes::Notes,
};
use crate::{
    session::{State, View},
    strings::slides as words,
    theme::*,
    ui::{Button, Control},
    viewer::{Bar, Stepper},
};
use gpui::{
    ActivityGuard, App, ClickEvent, Context, Keystroke, Role, Stateful, Task, Window, WindowHandle,
    WindowId, div, prelude::*, rgb,
};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

/// The ground around a slide whose shape differs from the screen's.
const STAGE: u32 = 0x0a0c14;

/// The speaker notes window.
#[derive(Default)]
enum Second {
    #[default]
    Closed,
    /// Asked for under this number, and not here yet.
    Opening(u64),
    Open(WindowHandle<Notes>),
    Failed(String),
}

/// What the notes window says, and what that was measured for.
struct Spoken {
    deck: Rc<Deck>,
    at: usize,
    width: f32,
    words: Rc<SlideLayout>,
    next: Option<Rc<SlideLayout>>,
}

/// A talk. It holds the deck's tab until it ends, so nothing else can close or move it.
pub(super) struct Presentation {
    pub id: String,
    pub tab: Tab,
    slug: String,
    started: Instant,
    /// Whether the file stopped being a deck, so its last good version is up.
    pub stale: bool,
    second: Second,
    spoken: Option<Spoken>,
    bar: Bar,
    /// Until the first click, which can be the second half of a double-click on Present.
    opening: bool,
    _awake: Task<gpui::Result<ActivityGuard>>,
}

impl Presentation {
    /// Whether the deck's tab was closed or another session opened. A lost connection or an empty
    /// dashboard says nothing about either.
    pub fn over(&self, next: &View) -> bool {
        matches!(next.status, State::Connected)
            && !next.chrome.slug.is_empty()
            && (next.chrome.slug != self.slug
                || !next.surfaces.tabs.iter().any(|tab| tab.id == self.id))
    }

    /// Takes a newer version of the deck, whichever tab is selected. Returns whether it changed.
    pub fn follow(&mut self, next: &View) -> bool {
        let Some(doc) = next.documents.get(&self.id) else {
            return false;
        };
        let stale = !doc.deck || doc.text.trim().is_empty();
        let mut changed = std::mem::replace(&mut self.stale, stale) != stale;
        if changed {
            // The files can be read again once the flag is back.
            self.tab.media.recheck(|_| true);
        }
        if !stale && !std::sync::Arc::ptr_eq(doc, &self.tab.doc) {
            self.tab.take(doc.clone());
            changed = true;
        }
        changed
    }

    /// The pictures in the notes window, if it is open.
    pub fn spoken(&self) -> impl Iterator<Item = &super::Source> {
        let open = matches!(self.second, Second::Open(_));
        let spoken = self.spoken.iter().filter(move |_| open);
        spoken
            .flat_map(|spoken| std::iter::once(&spoken.words).chain(&spoken.next))
            .flat_map(|words| words.pictures())
    }
}

fn close(window: WindowHandle<Notes>, cx: &mut App) {
    // The notes window itself can be asking.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    });
}

/// One drawing of the notes window.
pub(super) struct Page {
    pub at: usize,
    pub count: usize,
    pub elapsed: Duration,
    pub stale: bool,
    pub title: String,
    pub words: (gpui::AnyElement, String),
    /// The next slide, its title and that title drawn.
    pub next: Option<(gpui::AnyElement, String, gpui::AnyElement)>,
}

impl Slides {
    /// Starts a talk from the current slide.
    pub fn present(&mut self, cx: &mut Context<Self>) {
        let Some((id, mut tab)) = self
            .shown
            .clone()
            .and_then(|id| self.tabs.remove_entry(&id))
        else {
            return;
        };
        tab.audience = true;
        tab.arrive();
        self.talk = Some(Presentation {
            id,
            tab,
            slug: self.slug.clone(),
            started: cx.background_executor().now(),
            stale: false,
            second: Second::Closed,
            spoken: None,
            bar: Bar::default(),
            opening: true,
            _awake: cx.prevent_idle_sleep(words::PRESENTING),
        });
        self.wake(cx);
        self.moved(cx);
    }

    /// Ends the talk and gives its slide back to the pane. Returns the deck's tab.
    pub fn stop(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let mut talk = self.talk.take()?;
        if let Second::Open(window) = talk.second {
            close(window, cx);
        }
        talk.tab.audience = false;
        talk.tab.reported = None;
        talk.tab.media.recheck(|_| true);
        if self.shown.as_ref() != Some(&talk.id) {
            talk.tab.media.prune(&Default::default(), 0..0, cx);
        }
        self.tabs.insert(talk.id.clone(), talk.tab);
        self.reveal = true;
        self.moved(cx);
        Some(talk.id)
    }

    /// Runs a control in either window, unless it can do nothing now.
    pub fn turn(&mut self, op: Op, cx: &mut Context<Self>) {
        if self.talk.is_some() && self.enabled(None, 0, op) {
            self.act(op, "", cx);
        }
    }

    /// What a key does during a talk, in either window.
    pub fn talk_key(&self, stroke: &Keystroke) -> Option<Op> {
        let last = self.talk.as_ref()?.tab.deck.slides.len() - 1;
        if stroke.modifiers.modified() {
            return None;
        }
        Some(match stroke.key.as_str() {
            "right" | "space" | "pagedown" => Op::Step(1),
            "left" | "pageup" => Op::Step(-1),
            "home" => Op::Choose(0),
            "end" => Op::Choose(last),
            "escape" => Op::Stop,
            _ => return None,
        })
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        if let Some(talk) = &mut self.talk {
            talk.bar.wake(|this| Some(&mut this.talk.as_mut()?.bar), cx);
        }
    }

    fn clicked(&mut self, count: usize, cx: &mut Context<Self>) {
        let Some(talk) = &mut self.talk else {
            return;
        };
        let opening = std::mem::take(&mut talk.opening);
        if self.inputs.controls.top && !(opening && count == 2) {
            self.turn(Op::Step(1), cx);
        }
    }

    /// Closes the notes, or returns a number for the window to open.
    pub fn flip_notes(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        let talk = self.talk.as_mut()?;
        cx.notify();
        match std::mem::take(&mut talk.second) {
            Second::Open(window) => close(window, cx),
            Second::Opening(_) => (),
            Second::Closed | Second::Failed(_) => {
                self.serial += 1;
                talk.second = Second::Opening(self.serial);
                return Some(self.serial);
            }
        }
        None
    }

    /// Takes the window opened under `number`, or closes it if nobody waits for it now.
    pub fn notes_opened(
        &mut self,
        number: u64,
        result: gpui::Result<WindowHandle<Notes>>,
        cx: &mut Context<Self>,
    ) {
        let waiting =
            |talk: &&mut Presentation| matches!(talk.second, Second::Opening(n) if n == number);
        match (self.talk.as_mut().filter(waiting), result) {
            (Some(talk), Ok(window)) => talk.second = Second::Open(window),
            (Some(talk), Err(error)) => {
                talk.second = Second::Failed(words::no_notes(&error));
                self.wake(cx);
            }
            (None, Ok(window)) => close(window, cx),
            (None, Err(_)) => (),
        }
        cx.notify();
    }

    pub fn notes_closed(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if let Some(talk) = &mut self.talk
            && matches!(&talk.second, Second::Open(open) if open.window_id() == window)
        {
            talk.second = Second::Closed;
            cx.notify();
        }
    }

    /// The slides worth keeping ready: this one and its neighbours.
    pub(super) fn near(&self) -> std::ops::Range<usize> {
        self.tab().map_or(0..0, |tab| {
            tab.at.saturating_sub(1)..(tab.at + 2).min(tab.deck.slides.len())
        })
    }

    /// The slide as an audience sees it, as large as the window allows.
    pub(super) fn stage(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let system = cx.text_system().clone();
        let near = self.near();
        self.load(near.clone(), true, cx);
        let size = window.viewport_size();
        let width = size.width.min(size.height * (16. / 9.)).floor();
        let tab = self.tab_mut().unwrap();
        let at = tab.at;
        // The neighbours' pictures are made now, so that a step never shows a gap.
        for index in near.filter(|index| *index != at) {
            let layout = tab.layout(index, &system);
            let pictures = |source: &_| tab.media.picture(source);
            layout.prepare(index, width, &pictures, window, cx);
        }
        let layout = tab.layout(at, &system);
        let talk = self.talk.as_ref().unwrap();
        let bar = talk.bar.shown().then(|| {
            let step = Stepper::new(
                ["present-prev", "present-next"],
                ["Previous slide", "Next slide"],
                at + 1,
                talk.tab.deck.slides.len(),
                |control, by| self.bind(control, Op::Step(by)),
            );
            let step = Stepper {
                position: step.position.min_w(units(62.)),
                ..step
            };
            let open = matches!(talk.second, Second::Open(_) | Second::Opening(_));
            let notes = if open {
                words::CLOSE_NOTES
            } else {
                words::NOTES
            };
            let keys = [
                ("present-notes", notes, Op::Notes),
                ("present-stop", words::STOP, Op::Stop),
            ]
            .map(|(id, label, op)| self.bind(Control::button(id, label, Button::Neutral), op));
            let problem = match &talk.second {
                Second::Failed(problem) => Some(
                    row()
                        .id("present-problem")
                        .debug_selector(|| "present-problem".into())
                        .role(Role::Alert)
                        .aria_label(problem.clone())
                        .max_w(units(560.))
                        .px(units(12.))
                        .py(units(9.))
                        .gap(units(8.))
                        .rounded(units(RADIUS))
                        .bg(rgb(RAISED))
                        .text_color(rgb(GOLD))
                        .child(icon(Icon::Warning, GOLD))
                        .child(div().min_w_0().child(problem.clone()))
                        .into_any_element(),
                ),
                _ => None,
            };
            Bar::draw("present-bar", step, keys, problem)
        });
        div()
            .id("presentation")
            .debug_selector(|| "presentation".into())
            .role(Role::Group)
            .aria_label(words::PRESENTING)
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgb(STAGE))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.wake(cx)))
            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| this.clicked(e.click_count(), cx)))
            .child(self.frame(&layout, width))
            .children(bar)
    }

    /// What the notes window shows when it is `width` wide, in the interface's units.
    pub(super) fn page(
        &mut self,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Page> {
        let system = cx.text_system().clone();
        let now = cx.background_executor().now();
        let talk = self.talk.as_mut()?;
        let (deck, at) = (talk.tab.deck.clone(), talk.tab.at);
        let next = deck.slides.get(at + 1);
        let (wide, narrow) = ((width - 60.).max(1.), (width - 244.).max(1.));
        let known = talk.spoken.as_ref().is_some_and(|spoken| {
            Rc::ptr_eq(&spoken.deck, &deck) && spoken.at == at && spoken.width == width
        });
        if !known {
            let slide = &deck.slides[at];
            let note = deck::note(&slide.note());
            let words = |copy, title: &str, note, width| {
                Rc::new(SlideLayout::spoken(copy, title, note, width, &system))
            };
            talk.spoken = Some(Spoken {
                deck: deck.clone(),
                at,
                width,
                words: words(2 * COPY, &slide.title, Some(note.as_slice()), wide),
                next: next.map(|slide| words(2 * COPY + 1, &slide.title, None, narrow)),
            });
        }
        let near = self.near();
        self.load(near, true, cx);
        let talk = self.talk.as_mut()?;
        let preview = next.map(|_| talk.tab.layout(at + 1, &system));
        let spoken = talk.spoken.as_ref()?;
        let media = &talk.tab.media;
        let pictures = |source: &_| media.picture(source);
        let scaled = |width| pixels(window, width);
        Some(Page {
            at,
            count: deck.slides.len(),
            elapsed: now - talk.started,
            stale: talk.stale,
            title: deck.slides[at].title.clone(),
            words: (
                spoken.words.draw(scaled(wide), &pictures),
                spoken.words.lines.join("\n"),
            ),
            next: next
                .zip(preview)
                .zip(spoken.next.as_ref())
                .map(|((slide, preview), title)| {
                    (
                        preview.draw_as(COPY + at + 1, scaled(PREVIEW), &pictures),
                        slide.title.clone(),
                        title.draw(scaled(narrow), &pictures),
                    )
                }),
        })
    }

    /// How long the talk has run.
    pub(super) fn elapsed(&self, cx: &App) -> Option<Duration> {
        let started = self.talk.as_ref()?.started;
        Some(cx.background_executor().now() - started)
    }

    pub(super) fn scale(&self) -> f32 {
        self.inputs.controls.scale
    }
}

/// The width of the next slide in the notes window.
pub(super) const PREVIEW: f32 = 176.;
