use crate::input::Wheel;
use crate::session::Action;
use crate::terminal::{Pane, Size, Target, palette};
use crate::window::Workbench;
use alacritty_terminal::{
    grid::Scroll,
    term::{TermMode, cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, NamedColor},
};
use gpui::{
    App, Bounds, Context, CursorStyle, ElementInputHandler, FontWeight, MouseButton, Pixels, Point,
    TextAlign, TextRun, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use std::{cell::Cell, rc::Rc};

use crate::strings;
use crate::theme::*;
use crate::ui::{Status, Tone};

#[derive(Clone, Copy, Default)]
struct Layout {
    origin: Point<Pixels>,
    width: Pixels,
    height: Pixels,
}

impl Layout {
    fn measure(bounds: Bounds<Pixels>, window: &Window) -> Self {
        let system = window.text_system();
        let width = system
            .ch_advance(
                system.resolve_font(&mono_font()),
                pixels(window, TERMINAL.0),
            )
            .unwrap_or(pixels(window, 9.))
            .ceil();
        Self {
            origin: bounds.origin,
            width,
            height: pixels(window, TERMINAL.1),
        }
    }
    fn capacity(self, bounds: Bounds<Pixels>) -> Size {
        Size {
            cols: ((bounds.size.width / self.width) as usize).max(2),
            rows: ((bounds.size.height / self.height) as usize).max(1),
        }
    }
    fn observing(self, bounds: Bounds<Pixels>, grid: Size) -> Self {
        let horizontal = bounds.size.width / (self.width * grid.cols as f32);
        let vertical = bounds.size.height / (self.height * grid.rows as f32);
        let scale = horizontal.min(vertical).clamp(0.01, 1.);
        Self {
            width: self.width * scale,
            height: self.height * scale,
            ..self
        }
    }
    fn cell(self, p: Point<Pixels>) -> (usize, usize) {
        (
            ((p.x - self.origin.x) / self.width) as usize,
            ((p.y - self.origin.y) / self.height) as usize,
        )
    }
}

fn color(c: Color, colors: &Colors, ground: u32) -> u32 {
    let get = |i: usize| colors[i].unwrap_or_else(|| palette(i, ground));
    let value = match c {
        Color::Named(n) => get(n as usize),
        Color::Indexed(i) => get(i as usize),
        Color::Spec(value) => value,
    };
    u32::from_be_bytes([0, value.r, value.g, value.b])
}

fn faint(fg: u32, bg: u32) -> u32 {
    let (fg, bg) = (fg.to_be_bytes(), bg.to_be_bytes());
    u32::from_be_bytes(std::array::from_fn(|i| fg[i].midpoint(bg[i])))
}

fn paint(
    pane: &Pane,
    typing: bool,
    bounds: Bounds<Pixels>,
    layout: Layout,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let Layout { width, height, .. } = layout;
    let screen = pane.screen.lock().unwrap();
    let content = screen.term.renderable_content();
    let cursor = content.cursor;
    let mut caret = Bounds::new(bounds.origin, size(width, height));
    for cell in content.display_iter {
        let flags = cell.flags;
        if flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let x = cell.point.column.0;
        let y = cell.point.line.0 + content.display_offset as i32;
        let origin = point(
            bounds.left() + width * x as f32,
            bounds.top() + height * y as f32,
        );
        if origin.x >= bounds.right() || origin.y >= bounds.bottom() {
            continue;
        }
        let width = if flags.contains(Flags::WIDE_CHAR) {
            width * 2.
        } else {
            width
        };
        let rect = Bounds::new(origin, size(width, height));
        let mut fg = color(cell.fg, content.colors, pane.ground);
        let mut bg = color(cell.bg, content.colors, pane.ground);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if flags.contains(Flags::DIM) {
            fg = faint(fg, bg);
        }
        if content.selection.is_some_and(|s| s.contains(cell.point)) {
            bg = crate::theme::SELECTION;
            fg = crate::theme::BRIGHT;
        }
        if cursor.point == cell.point {
            caret = rect;
            if typing && cursor.shape != CursorShape::Hidden {
                bg = color(
                    Color::Named(NamedColor::Cursor),
                    content.colors,
                    pane.ground,
                );
                fg = if content.colors[NamedColor::Cursor].is_some() {
                    color(
                        Color::Named(NamedColor::Background),
                        content.colors,
                        pane.ground,
                    )
                } else {
                    crate::theme::ON_BLUE
                };
            }
        }
        if bg != pane.ground {
            window.paint_quad(fill(rect, rgb(bg)));
        }
        if flags.intersects(Flags::ALL_UNDERLINES) {
            window.paint_quad(fill(
                Bounds::new(point(origin.x, rect.bottom() - px(2.)), size(width, px(1.))),
                rgb(fg),
            ));
        }
        if cell.c == ' ' || cell.c.is_control() || flags.contains(Flags::HIDDEN) {
            continue;
        }
        let mut text = cell.c.to_string();
        if let Some(extra) = cell.zerowidth() {
            text.extend(extra);
        }
        let mut face = mono_font();
        if flags.contains(Flags::BOLD) {
            face.weight = FontWeight::BOLD;
        }
        let run = TextRun {
            len: text.len(),
            font: face,
            color: rgb(fg).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            text.into(),
            height * (TERMINAL.0 / TERMINAL.1),
            &[run],
            None,
        );
        let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
    }
    caret
}

pub(crate) struct Selection {
    target: Target,
    click: Option<Point<Pixels>>,
}

impl Selection {
    fn still(&self, position: Point<Pixels>) -> bool {
        self.click.is_some_and(|origin| {
            let delta = position - origin;
            f32::from(delta.x).hypot(f32::from(delta.y)) <= 4.
        })
    }
}

#[derive(Default)]
pub(crate) struct Grids(Vec<gpui::Entity<Grid>>);
impl Grids {
    pub fn sync(&mut self, next: &crate::session::View, reset: bool, cx: &mut Context<Workbench>) {
        if reset {
            self.0.clear();
        }
        let shell = next
            .selected_tab()
            .filter(|_| next.selected_kind() == "terminal");
        let visible = next.panes.iter().filter(|p| {
            !next.chrome.slug.is_empty()
                && matches!(next.status, crate::session::State::Connected)
                && (p.target.id == next.chrome.terminal || Some(p.target.id.as_str()) == shell)
        });
        let owner = cx.weak_entity();
        self.0 = visible
            .map(|p| {
                if let Some(grid) = self.0.iter().find(|grid| {
                    let t = &grid.read(cx).target;
                    t.id == p.target.id && t.lifetime == p.target.lifetime
                }) {
                    if grid.read(cx).target != p.target {
                        grid.update(cx, |g, _| {
                            g.selection.take();
                            g.wheel.take();
                            g.target.clone_from(&p.target);
                        });
                    }
                    grid.clone()
                } else {
                    cx.new(|_| Grid {
                        owner: owner.clone(),
                        target: p.target.clone(),
                        layout: Default::default(),
                        caret: Default::default(),
                        selection: Default::default(),
                        wheel: Default::default(),
                    })
                }
            })
            .collect();
    }
    pub fn get(&self, id: &str, cx: &App) -> Option<gpui::Entity<Grid>> {
        self.0
            .iter()
            .find(|grid| grid.read(cx).target.id == id)
            .cloned()
    }
    pub fn caret(&self, id: &str, cx: &App) -> Option<Bounds<Pixels>> {
        Some(self.get(id, cx)?.read(cx).caret.get())
    }
    pub fn release(&self, cx: &App) {
        for grid in &self.0 {
            grid.read(cx).selection.take();
        }
    }
    pub fn wake(&self, cx: &mut App) {
        for grid in &self.0 {
            cx.notify(grid.entity_id());
        }
    }
}
pub(crate) struct Grid {
    owner: gpui::WeakEntity<Workbench>,
    target: Target,
    layout: Rc<Cell<Layout>>,
    caret: Rc<Cell<Bounds<Pixels>>>,
    wheel: Rc<Cell<(u64, f32)>>,
    selection: Rc<std::cell::RefCell<Option<Selection>>>,
}

impl Render for Grid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner
            .update(cx, |main, cx| {
                main.view
                    .panes
                    .iter()
                    .find(|p| p.target == self.target)
                    .map(|p| main.terminal(p, self, cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(div)
    }
}
impl Workbench {
    fn terminal(&self, p: &Pane, grid: &Grid, cx: &mut Context<Self>) -> gpui::Div {
        self.count_draw(|counts| counts.terminals += 1);
        let mut body = column().flex_1().bg(rgb(p.ground)).overflow_hidden();
        if let Some(code) = p.exit {
            body = body.child(
                Status(
                    strings::exit(code),
                    if code == 0 {
                        Tone::Success
                    } else {
                        Tone::Failure
                    },
                )
                .label()
                .px_4()
                .pt_2(),
            );
        }
        body.child(
            column()
                .flex_1()
                .when_else(
                    p.target.id == self.view.chrome.terminal,
                    |d| {
                        if self.large() {
                            d.pl(units(22.)).pr(units(18.))
                        } else {
                            d.px(units(AGENT_MARGIN))
                        }
                    },
                    |d| d.px(units(16.)),
                )
                .py(units(14.))
                .overflow_hidden()
                .child(grid.element(p.clone(), self.typing(&p.target.id), self, cx)),
        )
    }
}
impl Grid {
    fn element(
        &self,
        pane: Pane,
        typing: bool,
        workbench: &Workbench,
        cx: &mut Context<Workbench>,
    ) -> impl IntoElement + use<> {
        let layout = self.layout.clone();
        let down_state = self.selection.clone();
        let drag_state = self.selection.clone();
        let up_state = self.selection.clone();
        let scroll_state = self.selection.clone();
        let down = layout.clone();
        let drag = layout.clone();
        let commands = workbench.commands.clone();
        let slot = crate::session::Slot::for_terminal(&workbench.view, &pane.target.id);
        let handle = workbench.focus.clone();
        let entity = cx.entity();
        let epoch = workbench.view.epoch;
        let selection = workbench.view.selection;
        let target = pane.target.clone();
        let menu_target = target.clone();
        let selecting_target = target.clone();
        let up_target = target.clone();
        let take = pane.ready() && !pane.writable();
        let input = typing && pane.accepts_input();
        let screen = pane.screen.clone();
        let selecting = screen.clone();
        let scrolling = screen.clone();
        let scroll_layout = layout.clone();
        let scroll_target = pane.target.clone();
        let wheel = self.wheel.clone();
        let writable = pane.writable();
        let caret = self.caret.clone();
        div()
            .debug_selector(|| format!("grid-{}", target.id))
            .id(format!("grid-{}", target.id))
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(pane.ground))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    if !this.accepts_grid(epoch, selection, &target) {
                        return;
                    }
                    this.grids.release(cx);
                    this.activate(target.clone(), window, cx);
                    let (col, row) = down.get().cell(e.position);
                    screen.lock().unwrap().select(col, row, true);
                    *down_state.borrow_mut() = Some(Selection {
                        target: target.clone(),
                        click: (take && !e.modifiers.modified()).then_some(e.position),
                    });
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    use crate::commands::{Address, Destination, Popup};
                    if !this.accepts_grid(epoch, selection, &menu_target) {
                        return;
                    }
                    let target = Destination::Terminal(menu_target.clone());
                    this.menu_origin = None;
                    this.menu_scroll = Default::default();
                    this.popup = Some(Popup::Edit(e.position, Address::new(&this.view, target)));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |_, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && let Some(selection) = &mut *drag_state.borrow_mut()
                    && selection.target == selecting_target
                    && !selection.still(e.position)
                {
                    selection.click = None;
                    let (col, row) = drag.get().cell(e.position);
                    selecting.lock().unwrap().select(col, row, false);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                    if !e.modifiers.modified()
                        && this.accepts_grid(epoch, selection, &up_target)
                        && let Some(selection) = up_state.take()
                        && selection.target == up_target
                        && selection.still(e.position)
                        && this.view.panes.iter().any(|pane| {
                            pane.target == up_target
                                && pane
                                    .screen
                                    .lock()
                                    .unwrap()
                                    .term
                                    .selection
                                    .as_ref()
                                    .is_none_or(|s| s.is_empty())
                        })
                    {
                        this.dispatch(Action::Click(up_target.clone()), cx);
                    }
                }),
            )
            .on_scroll(cx.listener(move |this, e: &gpui::ScrollEvent, _, cx| {
                let layout = scroll_layout.get();
                let delta = match e.delta {
                    // Linux GPUI reports three lines per wheel notch.
                    gpui::ScrollDelta::Lines(lines) if cfg!(target_os = "linux") => lines.y / 3.,
                    gpui::ScrollDelta::Lines(lines) => lines.y,
                    gpui::ScrollDelta::Pixels(pixels) => pixels.y / layout.height,
                };
                if delta == 0. || !this.accepts_grid(epoch, selection, &scroll_target) {
                    return;
                }
                cx.stop_propagation();
                if let Some(selection) = &mut *scroll_state.borrow_mut() {
                    selection.click = None;
                }
                let mut screen = scrolling.lock().unwrap();
                let mode = *screen.term.mode();
                let local =
                    !writable || !mode.intersects(TermMode::MOUSE_MODE | TermMode::ALT_SCREEN);
                let delta = if local && matches!(e.delta, gpui::ScrollDelta::Lines(_)) {
                    delta * 3.
                } else {
                    delta
                };
                let (previous, remainder) = wheel.get();
                let total =
                    if previous == screen.wheel_epoch && remainder.signum() == delta.signum() {
                        remainder + delta
                    } else {
                        delta
                    };
                wheel.set((screen.wheel_epoch, total.fract()));
                let steps = (total as i32).clamp(-32, 32);
                if steps == 0 {
                    return;
                }
                if local {
                    screen.scroll(Scroll::Delta(steps));
                    cx.notify();
                    return;
                }
                let (col, row) = layout.cell(e.position);
                if let Some(data) = Wheel::encode(
                    mode,
                    steps,
                    col.min(screen.size.cols - 1),
                    row.min(screen.size.rows - 1),
                ) {
                    let report = Wheel {
                        epoch: screen.wheel_epoch,
                        data,
                    };
                    drop(screen);
                    this.dispatch(Action::Wheel(scroll_target.clone(), report), cx);
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let natural = Layout::measure(bounds, window);
                        let size = natural.capacity(bounds);
                        if pane.writable() {
                            commands.resize(slot, pane.target.clone(), size);
                        } else {
                            pane.screen.lock().unwrap().fit(size);
                        }
                        layout.set(if pane.writable() {
                            natural
                        } else {
                            natural.observing(bounds, pane.screen.lock().unwrap().size)
                        });
                        let cursor = paint(&pane, input, bounds, layout.get(), window, cx);
                        if input {
                            caret.set(cursor);
                            window.handle_input(
                                &handle,
                                ElementInputHandler::new(bounds, entity),
                                cx,
                            );
                        }
                    },
                )
                .size_full(),
            )
    }
}
#[cfg(test)]
#[gpui::test]
fn ui_font_changes_leave_controller_rows_and_scaled_observer_hits_intact(
    cx: &mut gpui::TestAppContext,
) {
    struct Sample([Rc<Cell<Layout>>; 2]);
    impl Render for Sample {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut rows = div();
            for (text, sample) in [12., 36.].into_iter().zip(self.0.clone()) {
                rows = rows.child(
                    div().text_size(px(text)).line_height(px(text * 1.5)).child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| sample.set(Layout::measure(bounds, window)),
                        )
                        .size(px(12.)),
                    ),
                );
            }
            rows
        }
    }
    let samples = [Rc::new(Cell::default()), Rc::new(Cell::default())];
    let [a, b] = samples.clone();
    let (_, cx) = cx.add_window_view(move |_, _| Sample(samples));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = Bounds::new(point(px(11.), px(7.)), size(px(360.), px(201.)));
    let grid = Layout {
        origin: bounds.origin,
        ..a.get()
    };
    assert!(grid.width > px(0.));
    assert_eq!((grid.width, grid.height), (b.get().width, b.get().height));
    let capacity = grid.capacity(bounds);
    assert_eq!(grid.height, px(18.));
    assert_eq!(capacity.rows, 11);
    let last = |layout: Layout, size: Size| {
        let p = layout.origin
            + point(
                layout.width * (size.cols as f32 - 0.5),
                layout.height * (size.rows as f32 - 0.5),
            );
        assert!(bounds.contains(&p));
        assert_eq!(layout.cell(p), (size.cols - 1, size.rows - 1));
    };
    last(grid, capacity);
    // Fixed bounds keep changes to the surrounding chrome from masking unscaled cells.
    let zoomed = cx.update(|window, _| {
        crate::theme::set_scale(window, 1.5);
        Layout::measure(bounds, window)
    });
    let reduced = zoomed.capacity(bounds);
    assert_eq!(zoomed.height, px(27.));
    assert_eq!(reduced.rows, 7);
    assert!(reduced.rows < capacity.rows && reduced.cols < capacity.cols);
    last(zoomed, reduced);
    assert!(grid.width * (capacity.cols + 1) as f32 > bounds.size.width);
    assert!(grid.height * (capacity.rows + 1) as f32 > bounds.size.height);
    for remote in [
        Size {
            rows: capacity.rows * 2,
            ..capacity
        },
        Size {
            cols: capacity.cols * 3,
            ..capacity
        },
    ] {
        let fit = grid.observing(bounds, remote);
        last(fit, remote);
        let right = (fit.origin.x + fit.width * remote.cols as f32).round();
        let bottom = (fit.origin.y + fit.height * remote.rows as f32).round();
        assert!(right <= bounds.right() && bottom <= bounds.bottom());
        assert!(right == bounds.right() || bottom == bounds.bottom());
    }
}
