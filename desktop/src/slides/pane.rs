use super::{Op, Slides, Source, layout::SlideLayout};
use crate::{
    commands::{Copied, Intent},
    document::{path, short_path},
    markdown::{self, Marks, Page, Sheet, page_row},
    pane::{Event, MenuTarget},
    strings::{self, slides as words},
    theme::*,
    ui::{self, ActionIcon, Button, Control, KeySize, Tip as _},
    viewer::{self, Grid, Stepper},
};
use gpui::{
    AnyElement, Context, Div, MouseButton, Pixels, Role, Stateful, Window, div, prelude::*, px, rgb,
};
use std::{collections::HashSet, ops::Range, rc::Rc};

const CRUST: u32 = 0x131521;

impl Render for Slides {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draws.count(|draws| draws.slides += 1);
        let body = if self.talk.is_some() {
            div().child(self.stage(window, cx))
        } else {
            self.panel(window, cx)
        };
        body.child(self.watch(cx)).size_full()
    }
}

impl Slides {
    fn panel(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(tab) = self.tab() else {
            return column();
        };
        let all = tab.all;
        let inset = if self.inputs.width >= 550. {
            READING_MARGIN
        } else {
            14.
        };
        let content = if all {
            self.tiles(inset, window, cx)
        } else {
            self.one(inset, window, cx)
        };
        column().flex_1().child(
            column()
                .flex_1()
                .overflow_hidden()
                .id(format!("slides-{}", self.generation))
                .debug_selector(|| "slides".into())
                .role(Role::Group)
                .aria_label(words::NAME)
                .child(self.header(inset))
                .child(content)
                .child(self.footer(inset)),
        )
    }

    /// Reports the lines on screen whenever they are painted.
    fn watch(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        gpui::canvas(
            |_, _, _| (),
            move |_, _, _, cx| {
                let _ = owner.update(cx, |this, cx| {
                    if let Some((id, report)) = this.report() {
                        cx.emit(Event::Viewport(id, report));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// A slide at its place in the deck, with a name and its words for a screen reader.
    pub(super) fn frame(&self, layout: &Rc<SlideLayout>, width: Pixels) -> Stateful<Div> {
        let tab = self.tab().unwrap();
        let number = tab.at + 1;
        let pictures = |source: &Source| tab.media.picture(source);
        div()
            .relative()
            .flex_none()
            .w(width)
            .id(format!("slide-{number}"))
            .debug_selector(move || format!("slide-{number}"))
            .role(Role::Image)
            .aria_label(words::tile(number, &tab.slide().title))
            .aria_description(layout.lines.join("\n"))
            .child(layout.draw(width, &pictures))
    }

    fn header(&self, inset: f32) -> Div {
        let id = self.shown.clone().unwrap();
        let doc = &self.tab().unwrap().doc;
        let path = path(doc).to_owned();
        let copied = matches!(&self.inputs.copied, Some(Copied::Path(target)) if *target == id);
        let tip = path.clone();
        row()
            .flex_none()
            .h(units(64.))
            .pt(units(12.))
            .px(units(inset))
            .gap(units(10.))
            .child(icon(Icon::Slides, DIM))
            .child(
                LABEL
                    .apply(mono(div()))
                    .flex_none()
                    .text_color(rgb(ON_KEY))
                    .child(words::NAME),
            )
            .child(
                CAPTION
                    .apply(mono(div()))
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(QUIET))
                    .id("slides-source")
                    .role(Role::Label)
                    .aria_label(path.clone())
                    .tip(tip)
                    .child(short_path(&path)),
            )
            .child(self.inputs.controls.bind(
                Control::icon(
                    "slides-path",
                    if copied { strings::COPIED } else { "Copy path" },
                    ActionIcon::Copy(copied),
                    None,
                ),
                Intent::CopyPath(id, path),
                true,
            ))
    }

    fn footer(&self, inset: f32) -> Div {
        let tab = self.tab().unwrap();
        let switch = ui::segmented("Slide", "All slides", tab.all, |control, all| {
            self.bind(control, Op::All(all))
        });
        let step = Stepper::new(
            ["slides-prev", "slides-next"],
            ["Previous slide", "Next slide"],
            tab.at + 1,
            tab.deck.slides.len(),
            |control, by| self.bind(control, Op::Step(by)),
        );
        let present = Control::button("slides-present", words::PRESENT, Button::Primary)
            .size(KeySize::Large)
            .content(|key| key.aria_description(words::from(tab.at)));
        column()
            .flex_none()
            .bg(rgb(RAIL))
            .pl(units(inset))
            .pr(units(20.))
            .child(
                row()
                    .pt(units(14.))
                    .pb(units(8.))
                    .gap(units(13.))
                    .child(self.bind(present, Op::Present))
                    .child(
                        div()
                            .min_w_0()
                            .text_color(rgb(DIM))
                            .child(words::from(tab.at)),
                    ),
            )
            .child(step.row(switch))
    }

    /// Loads what these slides show and frees everything else.
    pub(super) fn load(&mut self, slides: Range<usize>, full: bool, cx: &mut Context<Self>) {
        let system = cx.text_system().clone();
        let id = self.id().cloned().unwrap();
        let mut keep: HashSet<_> = self
            .talk
            .iter()
            .flat_map(|talk| talk.spoken().cloned())
            .collect();
        let tab = self.tab_mut().unwrap();
        for i in slides.clone() {
            keep.extend(tab.deck.slides[i].sources());
            let layout = tab.layout(i, &system);
            keep.extend(layout.pictures().cloned());
        }
        for source in &keep {
            self.want(&id, source, full, cx);
        }
        self.tab_mut().unwrap().media.prune(&keep, slides, cx);
    }

    fn one(&mut self, inset: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let id = self.shown.clone().unwrap();
        let system = cx.text_system().clone();
        let at = self.tab().unwrap().at;
        self.load(self.near(), true, cx);
        let layout = self.tab_mut().unwrap().layout(at, &system);
        let width = pixels(window, (self.inputs.width - 2. * inset).max(1.)).floor();
        let frame = self
            .frame(&layout, width)
            .rounded(units(RADIUS))
            .shadow(vec![gpui::BoxShadow::new(
                px(0.),
                pixels(window, 6.),
                rgb(CRUST).into(),
            )])
            .child(
                // A link on the part that is cut off must not cover what is below.
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .children(self.links(&layout, width)),
            );
        let mut warnings = Vec::new();
        if layout.clipped {
            warnings.push(words::TOO_LONG);
        }
        if layout.small_diagram {
            warnings.push(words::SMALL_DIAGRAM);
        }
        warnings.extend(self.error);
        let mut body = column()
            .flex_none()
            .px(units(inset))
            .pt(units(8.))
            .pb(units(24.))
            .child(frame)
            .child(div().h(units(16.)));
        for (i, text) in warnings.into_iter().enumerate() {
            body = body.child(
                row()
                    .mt(units(8.))
                    .gap(units(8.))
                    .id(("slides-warning", i))
                    .debug_selector(move || format!("slides-warning-{i}"))
                    .role(Role::Alert)
                    .aria_label(text)
                    .text_color(rgb(GOLD))
                    .child(icon(Icon::Warning, GOLD))
                    .child(div().min_w_0().child(text)),
            );
        }
        let videos = self.here().map_or(0, |_| layout.videos.len());
        if self.rpc.is_some() && videos < layout.videos.len() {
            body = body.child(secondary().mt(units(12.)).child(words::VIDEO_THERE));
        }
        for i in 0..videos {
            let key = Control::button(("slides-play", i), words::PLAY, Button::Neutral);
            body = body.child(row().mt(units(12.)).child(self.bind(key, Op::Play(i))));
        }
        let body = body.child(self.note(&id));
        column().flex_1().child(
            column()
                .id(format!("slide-page-{id}-{at}"))
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
    }

    /// The speaker note, read as Markdown.
    fn note(&self, id: &str) -> Div {
        let tab = self.tab().unwrap();
        let note = tab.slide().note();
        let mut body = PROSE.apply(column()).mt(units(12.));
        if note.is_empty() {
            return body.child(
                div()
                    .mt(units(12.))
                    .text_color(rgb(QUIET))
                    .child(words::NO_NOTE),
            );
        }
        let sheet = Sheet {
            controls: &self.inputs.controls,
            links: &self.links,
            source: &tab.doc.source,
            copied: self.inputs.copied.as_ref(),
            interactive: false,
            connected: true,
        };
        let page = Page::Document(id.to_owned(), tab.doc.hash.clone());
        let lines: Vec<_> = note.lines().collect();
        let mut above = None;
        for (i, block) in markdown::parse(&note, true).iter().enumerate() {
            if block.empty() {
                continue;
            }
            let apart = above.is_none_or(|j: usize| {
                lines[j..i.min(lines.len())]
                    .iter()
                    .any(|line| line.trim().is_empty())
            });
            above = Some(i);
            let gap = match (block.well && !block.top, apart) {
                (true, _) => 0.,
                (_, true) => 12.,
                _ => 2.,
            };
            let line = div().w_full().text_color(rgb(TEXT)).mt(units(gap));
            let plain = |el, _: &Rc<_>, _: &_| (el, None);
            body = body.child(page_row(
                &sheet,
                page.clone(),
                i,
                block,
                line,
                Marks::default(),
                &plain,
            ));
        }
        body
    }

    /// Places a click target over each link.
    fn links(&self, layout: &SlideLayout, width: Pixels) -> Vec<AnyElement> {
        let controls = &self.inputs.controls;
        if !controls.top || controls.switching {
            return Vec::new();
        }
        let id = self.shown.clone().unwrap();
        let doc = &self.tab().unwrap().doc;
        let sheet = Sheet {
            controls,
            links: &self.links,
            source: &doc.source,
            copied: self.inputs.copied.as_ref(),
            interactive: true,
            connected: true,
        };
        let page = Page::Document(id, doc.hash.clone());
        layout
            .links
            .iter()
            .enumerate()
            .map(|(i, (at, url))| {
                let (intent, tip) = sheet.link(&page, url);
                let path = match &intent {
                    Intent::Open(path) => Some(path.clone()),
                    _ => None,
                };
                let (sink, stamp, target) =
                    (controls.sink.clone(), controls.stamp.clone(), page.clone());
                let menu = (sink.clone(), stamp.clone(), page.clone(), url.clone());
                let web = matches!(intent, Intent::OpenLink(..));
                at.over(width)
                    .id(format!("slide-link-{i}-{url}"))
                    .debug_selector(move || format!("slide-link-{i}"))
                    .cursor_pointer()
                    .role(Role::Link)
                    .aria_label(tip.clone())
                    .tip(tip)
                    .on_click(move |_, window, cx| {
                        let link = Event::Link {
                            stamp: stamp.clone(),
                            page: target.clone(),
                            intent: intent.clone(),
                        };
                        sink(link, window, cx);
                    })
                    .when(web, |d| {
                        // Opening a page leaves focus where it was.
                        d.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    })
                    .on_mouse_down(MouseButton::Right, move |e, window, cx| {
                        // Keeps focus in place until the menu has recorded where to return it.
                        window.prevent_default();
                        cx.stop_propagation();
                        let (sink, stamp, page, url) = &menu;
                        let menu = Event::Menu {
                            stamp: stamp.clone(),
                            at: e.position,
                            on: MenuTarget::Link(page.clone(), url.clone(), path.clone()),
                        };
                        sink(menu, window, cx);
                    })
                    .into_any_element()
            })
            .collect()
    }

    fn tiles(&mut self, inset: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let grid = Grid::new(self.inputs.width, inset);
        let tab = self.tab().unwrap();
        let (at, count) = (tab.at, tab.deck.slides.len());
        if std::mem::take(&mut self.reveal) {
            grid.reveal(&self.grid, at);
        }
        let width = pixels(window, grid.tile);
        grid.draw(
            "slides-grid",
            &self.grid,
            count,
            grid.tile * 9. / 16. + 49.,
            Self::show,
            move |this, i, cx| this.tile(i, grid.tile, width, cx),
            cx,
        )
    }

    /// Loads small pictures for the tiles on screen.
    fn show(&mut self, visible: Range<usize>, cx: &mut Context<Self>) {
        self.visible = visible.clone();
        if let Some(tab) = self.tab() {
            let count = tab.deck.slides.len();
            self.load(visible.start.min(count)..visible.end.min(count), false, cx);
        }
    }

    fn tile(
        &mut self,
        index: usize,
        tile: f32,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let system = cx.text_system().clone();
        let tab = self.tab_mut().unwrap();
        let layout = tab.layout(index, &system);
        let current = tab.at == index;
        let title = tab.deck.slides[index].title.clone();
        let pictures = |source: &Source| tab.media.picture(source);
        let frame = div()
            .relative()
            .w(width)
            .child(layout.draw(width, &pictures))
            .when(current, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset(units(-2.))
                        .border_2()
                        .border_color(rgb(BLUE))
                        .rounded(units(RADIUS)),
                )
            });
        let control = Control::feature(
            format!("slides-tile-{}", index + 1),
            words::tile(index + 1, &title),
        );
        let height = tile * 9. / 16. + 29.;
        let control = viewer::tile(control, tile, height, frame, current, index + 1, title);
        self.bind(control, Op::Choose(index)).into_any_element()
    }
}
