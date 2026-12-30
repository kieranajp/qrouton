mod deck;
mod draw;
mod host;
mod html;
mod layout;
mod media;
mod notes;
mod pane;
mod presentation;
mod still;

pub use deck::{Deck, Layout, Slide};
pub use layout::{Extent, Rect, SlideLayout, Source};
pub use media::Probe;
pub use still::Still;

use crate::{
    commands::{Copied, Intent},
    pane::{Controls, Draws, Event, LinkTargets, Sink, redraw, sink},
    session::{Rpc, State, View},
    ui::{self, Control},
};
use gpui::{Context, EventEmitter, TextSystem, UniformListScrollHandle};
use media::Media;
use presentation::Presentation;
use qrouton_rpc::v1::{Document, LineInterval, ViewportReport};
use std::{collections::HashMap, ops::Range, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Op {
    Step(i32),
    /// Opens a slide from the grid, counted from 0.
    Choose(usize),
    All(bool),
    /// Plays a video on the current slide, counted from 0.
    Play(usize),
    Present,
    Stop,
    /// Opens or closes the speaker notes.
    Notes,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Inputs {
    pub controls: Controls,
    pub width: f32,
    pub copied: Option<Copied>,
}

/// An open deck and the place in it.
struct Tab {
    doc: Arc<Document>,
    deck: Rc<Deck>,
    at: usize,
    all: bool,
    /// Measured slides, with the picture sizes each was measured for.
    layouts: HashMap<usize, (Vec<Extent>, Rc<SlideLayout>)>,
    media: Media,
    reported: Option<ViewportReport>,
    /// Whether it is on screen for others, who see no reasons for a failure.
    audience: bool,
}

impl Tab {
    fn new(doc: Arc<Document>) -> Self {
        let deck = Rc::new(Deck::parse(&doc.text));
        let mut media = Media::default();
        media.renew(&doc.asset_token);
        Self {
            at: if doc.line > 0 {
                deck.slide_at(doc.line as usize)
            } else {
                0
            },
            doc,
            deck,
            all: false,
            layouts: HashMap::new(),
            media,
            reported: None,
            audience: false,
        }
    }

    /// Takes a newer copy of the document and keeps the same slide. Returns whether its text
    /// changed, and whether it points at another line.
    fn take(&mut self, doc: Arc<Document>) -> (bool, bool) {
        let old = std::mem::replace(&mut self.doc, doc);
        let doc = &self.doc;
        let edited = doc.text != old.text;
        if edited {
            let deck = Rc::new(Deck::parse(&doc.text));
            self.at = deck.follow(&self.deck, self.at);
            self.deck = deck;
            self.layouts.clear();
        }
        if edited || doc.asset_token != old.asset_token {
            self.media.renew(&doc.asset_token);
        }
        let pointed =
            doc.line > 0 && (doc.focus != old.focus || doc.line != old.line || doc.to != old.to);
        (edited, pointed)
    }

    /// Takes a newer copy, and goes to the line it points at.
    fn refresh(&mut self, doc: Arc<Document>) -> (bool, bool) {
        let (edited, pointed) = self.take(doc);
        if pointed {
            self.at = self.deck.slide_at(self.doc.line as usize);
            self.all = false;
        }
        (edited, pointed)
    }

    fn slide(&self) -> &Slide {
        &self.deck.slides[self.at]
    }

    fn extent(&self, source: &Source) -> Extent {
        match self.media.extent(source) {
            Extent::Failed(_) if self.audience && matches!(source, Source::Diagram(_)) => {
                Extent::Hidden
            }
            extent => extent,
        }
    }

    fn layout(&mut self, index: usize, system: &Arc<TextSystem>) -> Rc<SlideLayout> {
        let sizes: Vec<_> = self.deck.slides[index]
            .sources()
            .iter()
            .map(|source| self.extent(source))
            .collect();
        if let Some((known, layout)) = self.layouts.get(&index)
            && *known == sizes
        {
            return layout.clone();
        }
        let extent = |source: &Source| self.extent(source);
        let layout = Rc::new(SlideLayout::new(&self.deck, index, &extent, system));
        self.layouts.insert(index, (sizes, layout.clone()));
        layout
    }

    /// Reads the versions of the current slide's files again.
    fn arrive(&mut self) {
        let sources = self.slide().sources();
        self.media
            .recheck(|src| sources.contains(&Source::File(src.to_owned())));
    }
}

/// The open decks. It draws the selected one.
#[derive(Default)]
pub(crate) struct Slides {
    inputs: Inputs,
    draws: Draws,
    rpc: Option<Rpc>,
    links: Arc<LinkTargets>,
    slug: String,
    tabs: HashMap<String, Tab>,
    /// The selected deck.
    shown: Option<String>,
    /// The talk, which holds its deck's tab while it lasts.
    talk: Option<Presentation>,
    generation: u64,
    serial: u64,
    grid: UniformListScrollHandle,
    reveal: bool,
    /// The tiles on screen.
    visible: Range<usize>,
    /// Set while the window has refused a viewport report, so that the next snapshot retries it.
    owed: bool,
    playing: Option<media::Job>,
    error: Option<&'static str>,
}

impl EventEmitter<Event> for Slides {}

impl View {
    /// The selected document, if it is a deck now. The tab's own flag can be out of date.
    pub(crate) fn deck_doc(&self) -> Option<(&str, &Arc<Document>)> {
        let id = self.selected_tab()?;
        let doc = self.documents.get(id)?;
        (doc.deck && self.document_tab(id)).then_some((id, doc))
    }
}

impl Slides {
    pub fn new(draws: Draws, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            let talk = this.talk.iter_mut().map(|talk| &mut talk.tab);
            for tab in this.tabs.values_mut().chain(talk) {
                tab.media.clear(cx);
            }
        })
        .detach();
        Self {
            inputs: Inputs {
                controls: Controls {
                    sink: sink(cx),
                    ..Default::default()
                },
                ..Default::default()
            },
            draws,
            ..Default::default()
        }
    }
    pub fn sink(&self) -> Sink {
        self.inputs.controls.sink.clone()
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    /// `drawing` says the window is mid-draw, when GPUI ignores a notify.
    pub fn accept(&mut self, next: Inputs, drawing: bool, cx: &mut Context<Self>) {
        if self.inputs == next {
            return;
        }
        let previous = std::mem::replace(&mut self.inputs, next);
        let resized = Inputs {
            width: self.inputs.width,
            ..previous
        };
        redraw(drawing, self.inputs == resized, cx);
    }

    /// Takes a new snapshot. Returns whether another deck, or none, is selected now, and whether
    /// that ended a talk.
    pub fn reconcile(
        &mut self,
        next: &View,
        links: &Arc<LinkTargets>,
        cx: &mut Context<Self>,
    ) -> (bool, bool) {
        let ended = self.talk.as_ref().is_some_and(|talk| talk.over(next));
        if ended {
            self.stop(cx);
        }
        // A cached pane would not otherwise retry the files it had no connection for.
        if self.rpc.is_some() != next.rpc.is_some() || std::mem::take(&mut self.owed) {
            cx.notify();
        }
        let same = match (&self.rpc, &next.rpc) {
            (Some(old), Some(new)) => old.same_connection(new),
            (old, new) => old.is_none() && new.is_none(),
        };
        if !same {
            let talk = self.talk.iter_mut().map(|talk| &mut talk.tab);
            for tab in self.tabs.values_mut().chain(talk) {
                tab.media.abandon();
            }
            cx.notify();
        }
        self.rpc.clone_from(&next.rpc);
        if self.links != *links {
            self.links = links.clone();
            cx.notify();
        }
        let connected = matches!(next.status, State::Connected);
        if connected {
            let same = self.slug == next.chrome.slug;
            self.slug.clone_from(&next.chrome.slug);
            self.tabs.retain(|id, tab| {
                let open = same && next.surfaces.tabs.iter().any(|t| t.id == *id);
                if !open {
                    tab.media.clear(cx);
                }
                open
            });
        }
        let shown = next.deck_doc().filter(|_| connected);
        let id = shown.map(|(id, _)| id.to_owned());
        let changed = self.shown != id;
        if changed {
            if let Some(tab) = self.shown.as_ref().and_then(|id| self.tabs.get_mut(id)) {
                tab.media.prune(&Default::default(), 0..0, cx);
                tab.reported = None;
            }
            if let Some(talk) = &mut self.talk {
                talk.tab.reported = None;
            }
            self.shown = id;
            self.reveal = true;
            self.moved(cx);
        }
        if let Some(talk) = &mut self.talk {
            let id = talk.id.clone();
            if connected && talk.follow(next) {
                self.moved(cx);
            }
            self.drawn(&id, next.diagrams.get(&id), cx);
        }
        if let Some((id, doc)) = shown.filter(|(id, _)| !self.presents(id)) {
            match self.tabs.get_mut(id) {
                Some(tab) if Arc::ptr_eq(&tab.doc, doc) => (),
                Some(tab) if tab.doc.source == doc.source => {
                    let (edited, pointed) = tab.refresh(doc.clone());
                    if edited || pointed {
                        self.moved(cx);
                    }
                    self.reveal |= pointed;
                    cx.notify();
                }
                _ => {
                    if let Some(mut old) = self.tabs.insert(id.to_owned(), Tab::new(doc.clone())) {
                        old.media.clear(cx);
                    }
                    self.moved(cx);
                }
            }
            if changed && let Some(tab) = self.tabs.get_mut(id) {
                tab.arrive();
            }
            self.drawn(id, next.diagrams.get(id), cx);
        }
        (changed, ended)
    }

    fn presents(&self, id: &str) -> bool {
        self.talk.as_ref().is_some_and(|talk| talk.id == id)
    }

    /// Makes controls drawn before now stale.
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.error = None;
        self.playing = None;
        cx.notify();
    }

    /// The deck on screen.
    fn id(&self) -> Option<&String> {
        let talk = self.talk.as_ref().map(|talk| &talk.id);
        talk.or(self.shown.as_ref())
    }
    fn tab(&self) -> Option<&Tab> {
        match &self.talk {
            Some(talk) => Some(&talk.tab),
            None => self.tabs.get(self.shown.as_ref()?),
        }
    }
    fn tab_mut(&mut self) -> Option<&mut Tab> {
        match &mut self.talk {
            Some(talk) => Some(&mut talk.tab),
            None => self.tabs.get_mut(self.shown.as_ref()?),
        }
    }

    /// The deck on screen and its hash, if it has diagrams.
    pub fn diagrams(&self) -> Option<(String, String)> {
        let tab = self.tab()?;
        (!tab.deck.diagrams().is_empty())
            .then(|| (self.id().cloned().unwrap(), tab.doc.hash.clone()))
    }

    /// `live` is the deck the window shows now, which a drawing can lag behind. A talk's keys work
    /// whatever the window behind it shows.
    pub fn enabled(&self, live: Option<&str>, stamp: u64, op: Op) -> bool {
        if let Some(talk) = &self.talk {
            let (at, count) = (talk.tab.at, talk.tab.deck.slides.len());
            return match op {
                Op::Step(by) => at
                    .checked_add_signed(by as isize)
                    .is_some_and(|at| at < count),
                Op::Choose(at) => at < count,
                Op::Stop | Op::Notes => true,
                Op::All(_) | Op::Play(_) | Op::Present => false,
            };
        }
        let Some(tab) = self
            .tab()
            .filter(|_| self.generation == stamp && self.shown.as_deref() == live)
        else {
            return false;
        };
        let count = tab.deck.slides.len();
        match op {
            Op::Step(by) => tab
                .at
                .checked_add_signed(by as isize)
                .is_some_and(|at| at < count),
            Op::Choose(at) => tab.all && at < count,
            Op::All(_) | Op::Present => true,
            Op::Stop | Op::Notes => false,
            Op::Play(_) => {
                let can = self.here().is_some_and(crate::capabilities::can_open);
                !tab.all && self.playing.is_none() && can
            }
        }
    }

    fn bind(&self, control: Control, op: Op) -> ui::Action {
        self.inputs.controls.bind(
            control,
            Intent::Slides(self.generation, op),
            self.enabled(self.shown.as_deref(), self.generation, op),
        )
    }

    /// `root` is the session's folder.
    pub fn act(&mut self, op: Op, root: &str, cx: &mut Context<Self>) {
        let talking = self.talk.is_some();
        let Some(tab) = self.tab_mut() else {
            return;
        };
        let before = tab.at;
        match op {
            Op::Step(by) => tab.at = tab.at.saturating_add_signed(by as isize),
            Op::Choose(at) => {
                tab.at = at;
                // A talk started from the grid goes back to it.
                tab.all &= talking;
            }
            Op::All(all) => tab.all = all,
            Op::Present => return self.present(cx),
            Op::Stop | Op::Notes => return,
            Op::Play(index) => return self.play(index, root, cx),
        }
        if tab.at != before || !tab.all {
            tab.arrive();
        }
        self.reveal = true;
        self.moved(cx);
    }

    fn here(&self) -> Option<crate::machine::Here> {
        self.rpc.as_ref()?.machine.here()
    }

    fn play(&mut self, index: usize, root: &str, cx: &mut Context<Self>) {
        let system = cx.text_system().clone();
        let (Some(rpc), Some(here)) = (self.rpc.clone(), self.here()) else {
            return;
        };
        let Some(tab) = self.tab_mut() else {
            return;
        };
        let at = tab.at;
        let Some(src) = tab.layout(at, &system).videos.get(index).cloned() else {
            return;
        };
        let (token, deck) = (tab.doc.asset_token.clone(), tab.doc.source.clone());
        let root = root.into();
        let stamp = self.generation;
        self.error = None;
        let job = rpc.dispatch(
            cx,
            move |rpc| media::play(here, rpc, token, src, deck, root),
            move |this, result, _| {
                if this.generation == stamp {
                    this.playing = None;
                    this.error = result.is_err().then_some(crate::strings::slides::NO_PLAYER);
                }
            },
        );
        self.playing = Some(media::Job(job));
        cx.notify();
    }

    /// Returns the lines on screen unless they match the last report.
    fn report(&mut self) -> Option<(String, ViewportReport)> {
        let id = self.shown.clone()?;
        let talking = self.talk.is_some();
        if talking && !self.presents(&id) {
            return None;
        }
        let visible = self.visible.clone();
        let tab = self.tab_mut()?;
        let count = tab.deck.slides.len();
        let slides = if tab.all && !talking {
            visible.start.min(count)..visible.end.min(count)
        } else {
            tab.at..tab.at + 1
        };
        let report = ViewportReport {
            epoch: tab.doc.viewport_epoch,
            selected: true,
            available: true,
            intervals: tab.deck.slides[slides]
                .iter()
                .map(|slide| LineInterval {
                    line: *slide.lines.start() as i32,
                    to: *slide.lines.end() as i32,
                })
                .collect(),
            ..Default::default()
        };
        if tab.reported.as_ref() == Some(&report) {
            return None;
        }
        tab.reported = Some(report.clone());
        Some((id, report))
    }

    pub fn refuse_report(&mut self) {
        self.owed = true;
        if let Some(tab) = self.tab_mut() {
            tab.reported = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Entity, TestAppContext};
    use qrouton_rpc::v1::Tab as Window;

    fn deck(text: &str, rpc: Option<Rpc>) -> View {
        let mut view = View {
            status: State::Connected,
            rpc,
            ..Default::default()
        };
        view.surfaces.tabs.push(Window {
            id: "deck".into(),
            kind: "document".into(),
            ..Default::default()
        });
        view.surfaces.selected = "deck".into();
        let doc = Document {
            text: text.into(),
            deck: true,
            viewport_epoch: 4,
            ..Default::default()
        };
        view.documents.insert("deck".into(), doc.into());
        view
    }

    fn open(text: &str, rpc: Option<Rpc>, cx: &mut TestAppContext) -> Entity<Slides> {
        let view = deck(text, rpc);
        let slides = cx.new(|cx| Slides::new(Draws::default(), cx));
        slides.update(cx, |slides, cx| {
            slides.reconcile(&view, &Default::default(), cx)
        });
        slides
    }

    // The cancelled job still replies, and its reply is an error.
    #[gpui::test]
    fn leaving_a_slide_while_its_picture_loads_does_not_fail_the_picture(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let text = "![](a.png)\n\n---\n\nText";
        let slides = open(text, Some(Rpc::unreachable(&runtime)), cx);
        let a = Source::File("a.png".into());
        slides.update(cx, |slides, cx| slides.load(0..1, true, cx));
        slides.update(cx, |slides, cx| slides.load(1..2, true, cx));
        for _ in 0..5 {
            runtime.block_on(tokio::task::yield_now());
            cx.run_until_parked();
        }
        let extent = |cx: &mut TestAppContext| {
            slides.read_with(cx, |slides, _| slides.tab().unwrap().media.extent(&a))
        };
        assert_eq!(extent(cx), Extent::Waiting);
        slides.update(cx, |slides, cx| slides.load(0..1, true, cx));
        let done = (0..5000).any(|_| {
            runtime
                .block_on(async { tokio::time::sleep(std::time::Duration::from_millis(1)).await });
            cx.run_until_parked();
            extent(cx) != Extent::Waiting
        });
        assert!(done, "the picture was never asked for again");
    }

    // Catches a deck that plays this computer's video of the same name.
    #[gpui::test]
    fn a_remote_deck_never_plays_a_video_here(cx: &mut TestAppContext) {
        use crate::machine::Machine;
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for (machine, here) in [(Machine::default(), true), (Machine::away("forge"), false)] {
            let rpc = Rpc::away(&runtime, machine);
            let slides = open("<video src=\"a.mp4\"></video>", Some(rpc), cx);
            slides.update(cx, |slides, cx| {
                if !here {
                    let stamp = slides.generation();
                    assert!(!slides.enabled(Some("deck"), stamp, Op::Play(0)));
                }
                slides.play(0, "/tmp", cx);
                assert_eq!(slides.playing.is_some(), here);
            });
        }
    }

    // The grid measures its tiles before it asks for their pictures.
    #[gpui::test]
    fn a_picture_that_is_never_asked_for_says_so_at_once(cx: &mut TestAppContext) {
        let slides = open("![](https://example.com/a.png)", None, cx);
        slides.update(cx, |slides, cx| {
            let system = cx.text_system().clone();
            let layout = slides.tab_mut().unwrap().layout(0, &system);
            assert_eq!(layout.lines.join(" "), crate::strings::slides::REMOTE);
        });
    }

    // The agent would go on believing the user sees the previous slide.
    #[gpui::test]
    fn the_lines_on_screen_are_reported_once_and_again_after_a_refusal(cx: &mut TestAppContext) {
        let slides = open("# A\n\n---\n\n# B\n\ntext", None, cx);
        slides.update(cx, |slides, cx| {
            let lines = |slides: &mut Slides| {
                let (id, report) = slides.report()?;
                assert_eq!((id.as_str(), report.epoch), ("deck", 4));
                Some(
                    report
                        .intervals
                        .iter()
                        .map(|i| (i.line, i.to))
                        .collect::<Vec<_>>(),
                )
            };
            assert_eq!(lines(slides), Some(vec![(1, 1)]));
            assert_eq!(lines(slides), None);
            slides.refuse_report();
            assert_eq!(lines(slides), Some(vec![(1, 1)]));
            slides.act(Op::Step(1), "", cx);
            assert_eq!(lines(slides), Some(vec![(5, 7)]));
            slides.act(Op::All(true), "", cx);
            slides.visible = 0..9;
            assert_eq!(lines(slides), Some(vec![(1, 1), (5, 7)]));
        });
    }

    // The daemon is told a deck is hidden when another tab is selected.
    #[gpui::test]
    fn a_deck_selected_again_during_a_talk_reports_its_lines_again(cx: &mut TestAppContext) {
        let mut view = deck("# A", None);
        let slides = open("# A", None, cx);
        slides.update(cx, |slides, cx| {
            slides.present(cx);
            assert!(slides.report().is_some());
            assert!(slides.report().is_none());
            view.surfaces.selected = "shell".into();
            slides.reconcile(&view, &Default::default(), cx);
            assert!(slides.report().is_none());
            view.surfaces.selected = "deck".into();
            slides.reconcile(&view, &Default::default(), cx);
            assert!(slides.report().is_some());
        });
    }

    #[gpui::test]
    fn only_a_deck_with_a_diagram_asks_for_drawings(cx: &mut TestAppContext) {
        let plain = open("# A\n\n```go\nx\n```", None, cx);
        assert!(plain.read_with(cx, |slides, _| slides.diagrams().is_none()));
        let drawn = open("# A\n\n---\n\n```d2\na\n```", None, cx);
        assert!(drawn.read_with(cx, |slides, _| slides.diagrams().is_some()));
    }

    fn settle(runtime: &tokio::runtime::Runtime, cx: &mut TestAppContext) {
        for _ in 0..200 {
            let nap = tokio::time::sleep(std::time::Duration::from_millis(1));
            runtime.block_on(async { nap.await });
            cx.run_until_parked();
        }
    }

    // The deck's token stops working while its file is not a deck.
    #[gpui::test]
    fn a_picture_on_screen_outlasts_a_failed_check_during_a_talk(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = runtime.enter();
        let slides = open("![](a.png)", Some(Rpc::unreachable(&runtime)), cx);
        let a = Source::File("a.png".into());
        let ready = |slides: &Slides| {
            matches!(slides.tab().unwrap().media.extent(&a), Extent::Ready { .. })
        };
        for talking in [true, false] {
            slides.update(cx, |slides, cx| {
                let mut png = std::io::Cursor::new(Vec::new());
                let image = image::RgbaImage::new(4, 4);
                image.write_to(&mut png, image::ImageFormat::Png).unwrap();
                let files = HashMap::from([("a.png".to_owned(), png.into_inner())]);
                let media = Media::offline(&files, &HashMap::new(), cx.entity_id());
                slides.tab_mut().unwrap().media = media;
                if talking {
                    slides.present(cx);
                } else {
                    slides.tab_mut().unwrap().arrive();
                }
                assert!(ready(slides));
                let asked = slides.serial;
                slides.load(0..1, talking, cx);
                // The file may have changed since the pane read it.
                assert_eq!(slides.serial, asked + 1);
            });
            settle(&runtime, cx);
            // Each failure redraws, so asking again at once would never end.
            slides.update(cx, |slides, cx| {
                let asked = slides.serial;
                slides.load(0..1, talking, cx);
                assert_eq!(slides.serial, asked);
                if talking {
                    // Freed once its slide is far away, it is wanted again beside it.
                    let media = &mut slides.tab_mut().unwrap().media;
                    media.prune(&Default::default(), 0..0, cx);
                    slides.load(0..1, true, cx);
                    assert_eq!(slides.serial, asked + 1);
                }
            });
            assert_eq!(slides.read_with(cx, |s, _| ready(s)), talking);
            slides.update(cx, |slides, cx| {
                slides.stop(cx);
            });
        }
    }

    // The slide would say Loading, or that its file is unavailable, for the rest of the talk.
    #[gpui::test]
    fn a_picture_is_asked_for_again_once_the_connection_or_the_flag_returns(
        cx: &mut TestAppContext,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = runtime.enter();
        let text = "![](a.png)";
        for (failed, flag) in [(false, false), (true, false), (true, true)] {
            let rpc = Rpc::unreachable(&runtime);
            let slides = open(text, Some(rpc.clone()), cx);
            slides.update(cx, |slides, cx| {
                slides.present(cx);
                slides.load(0..1, true, cx);
            });
            if failed {
                settle(&runtime, cx);
            }
            slides.update(cx, |slides, cx| {
                let asked = slides.serial;
                let mut view = View {
                    rpc: flag.then_some(rpc),
                    status: if flag {
                        State::Connected
                    } else {
                        State::Error("gone".into())
                    },
                    ..Default::default()
                };
                let mut doc = Document {
                    text: text.into(),
                    ..Default::default()
                };
                view.documents.insert("deck".into(), doc.clone().into());
                slides.reconcile(&view, &Default::default(), cx);
                doc.deck = true;
                view.documents.insert("deck".into(), doc.into());
                view.status = State::Connected;
                view.rpc = view.rpc.or_else(|| Some(Rpc::unreachable(&runtime)));
                slides.reconcile(&view, &Default::default(), cx);
                slides.load(0..1, true, cx);
                assert_eq!(slides.serial, asked + 1, "failed={failed} flag={flag}");
            });
        }
    }

    // An audience would read the daemon's error and the diagram's source.
    #[gpui::test]
    fn a_failed_diagram_gives_its_reason_in_the_pane_and_not_on_screen(cx: &mut TestAppContext) {
        let slides = open("```d2\na ->\n```", None, cx);
        let lines = |slides: &mut Slides, cx: &mut Context<Slides>| {
            let system = cx.text_system().clone();
            let layout = slides.tab_mut().unwrap().layout(0, &system);
            layout.lines.join(" ")
        };
        slides.update(cx, |slides, cx| {
            let mut replies = crate::diagrams::Diagrams::default();
            let failed = qrouton_rpc::v1::RenderedDiagram {
                line: 1,
                error: "Line 1 is unfinished.".into(),
                ..Default::default()
            };
            assert!(replies.accept(failed));
            slides.drawn("deck", Some(&replies), cx);
            assert!(lines(slides, cx).contains("Line 1 is unfinished. a ->"));
            slides.present(cx);
            assert_eq!(lines(slides, cx), crate::strings::slides::NO_DIAGRAM);
            slides.stop(cx);
            assert!(lines(slides, cx).contains("a ->"));
        });
    }
}
