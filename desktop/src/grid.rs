use crate::input::{Gesture, Mouse};
use crate::session::Action;
use crate::terminal::{Pane, Screen, Size, Target, palette};
use crate::window::Workbench;
use alacritty_terminal::{
    grid::Scroll,
    term::{TermMode, cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, NamedColor},
};
use gpui::{
    App, Bounds, Context, CursorStyle, ElementInputHandler, FontWeight, Modifiers, MouseButton,
    Pixels, Point, TextAlign, TextRun, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};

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
    fn clamped(self, p: Point<Pixels>, grid: Size) -> (usize, usize) {
        let (col, row) = self.cell(p);
        (col.min(grid.cols - 1), row.min(grid.rows - 1))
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
    screen: Arc<Mutex<Screen>>,
    owner: Owner,
}

enum Owner {
    Local { click: Option<Point<Pixels>> },
    Program(MouseButton),
}

/// Whether a button coming up ends a press. A Mac calls the left button right while Ctrl is
/// held, so pressing or letting go of Ctrl changes its name halfway.
pub(crate) fn ends(held: MouseButton, up: MouseButton, mac: bool) -> bool {
    let one_button = |button| matches!(button, MouseButton::Left | MouseButton::Right);
    held == up || mac && one_button(held) && one_button(up)
}

/// Sends a press to the program in one terminal, and remembers the button until it comes up.
#[derive(Clone)]
struct Presses {
    target: Target,
    screen: Arc<Mutex<Screen>>,
    writable: bool,
    layout: Rc<Cell<Layout>>,
    held: Rc<std::cell::RefCell<Option<Selection>>>,
    reported: Rc<Cell<Option<(usize, usize)>>>,
}

impl Presses {
    /// Whether the program asked for the mouse, even where this window cannot send it a press.
    fn wanted(&self, modifiers: Modifiers) -> bool {
        let screen = self.screen.lock().unwrap();
        !modifiers.shift && screen.term.mode().intersects(TermMode::MOUSE_MODE)
    }
    fn reach_program(&self, modifiers: Modifiers) -> bool {
        self.writable && self.wanted(modifiers) && self.screen.lock().unwrap().scrolled_back() == 0
    }
    fn send(&self, this: &mut Workbench, e: &gpui::MouseDownEvent, cx: &mut Context<Workbench>) {
        let screen = self.screen.lock().unwrap();
        let cell = self.layout.get().clamped(e.position, screen.size);
        let report = Mouse::button(&screen, e.button, Gesture::Press, e.modifiers, cell);
        drop(screen);
        // A press the program never got must not be followed by a drag or release.
        if report.is_some_and(|report| this.report(self.target.clone(), report, cx)) {
            self.reported.set(Some(cell));
            *self.held.borrow_mut() = Some(Selection {
                target: self.target.clone(),
                screen: self.screen.clone(),
                owner: Owner::Program(e.button),
            });
        }
    }
    /// Gives a right or middle press to the program, along with the keyboard.
    fn press(
        &self,
        this: &mut Workbench,
        e: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        this.release_grids(None, e.position, e.modifiers, cx);
        this.activate(self.target.clone(), window, cx);
        cx.notify();
        self.send(this, e, cx);
    }
}

fn still(click: Option<Point<Pixels>>, position: Point<Pixels>) -> bool {
    click.is_some_and(|origin| {
        let delta = position - origin;
        f32::from(delta.x).hypot(f32::from(delta.y)) <= 4.
    })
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
                            g.keep_selecting(&p.target);
                            g.wheel.take();
                            g.reported.take();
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
                        reported: Default::default(),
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
    pub fn pressed(&self, cx: &App) -> bool {
        self.0.iter().any(|grid| {
            let held = grid.read(cx).selection.borrow();
            held.as_ref()
                .is_some_and(|held| matches!(held.owner, Owner::Program(_)))
        })
    }
    /// Ends the press that `up` belongs to, or any press when there is no button to name.
    /// A button that ends a selection also shares its text.
    pub fn release(
        &self,
        up: Option<MouseButton>,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &App,
    ) -> Option<(Target, Mouse)> {
        let mut report = None;
        for grid in &self.0 {
            let grid = grid.read(cx);
            let mut selection = grid.selection.borrow_mut();
            let ended = selection.take_if(|held| {
                let button = match held.owner {
                    Owner::Local { .. } => MouseButton::Left,
                    Owner::Program(button) => button,
                };
                up.is_none_or(|up| ends(button, up, cfg!(target_os = "macos")))
            });
            let Some(Selection {
                target,
                screen,
                owner,
            }) = ended
            else {
                continue;
            };
            let screen = screen.lock().unwrap();
            if let Owner::Program(button) = owner {
                let (col, row) = grid.layout.get().clamped(position, screen.size);
                // The program only knows its live screen, which scrolling back moves down.
                let cell = (col, row.saturating_sub(screen.scrolled_back()));
                grid.reported.set(Some(cell));
                report = Mouse::button(&screen, button, Gesture::Release, modifiers, cell)
                    .map(|report| (target, report));
            } else if up.is_some()
                && let Some(text) = screen.selected_text()
            {
                crate::platform::write_primary(text, cx);
            }
        }
        report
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
    wheel: Rc<Cell<((u64, bool), f32)>>,
    reported: Rc<Cell<Option<(usize, usize)>>>,
    selection: Rc<std::cell::RefCell<Option<Selection>>>,
}

impl Grid {
    /// The first press in a terminal can bring this window a new grant. A selection outlives that,
    /// but a press the program holds does not, and nor does a click that would ask for control.
    fn keep_selecting(&self, target: &Target) {
        let mut selection = self.selection.borrow_mut();
        match selection.as_mut() {
            Some(Selection {
                target: held,
                owner: Owner::Local { click },
                ..
            }) => {
                held.clone_from(target);
                *click = None;
            }
            _ => *selection = None,
        }
    }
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
        let left = Presses {
            target: target.clone(),
            screen: screen.clone(),
            writable,
            layout: layout.clone(),
            held: self.selection.clone(),
            reported: self.reported.clone(),
        };
        let right = left.clone();
        let middle = left.clone();
        let moved_cell = self.reported.clone();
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
                    if !this.accepts_grid(epoch, selection, &left.target) {
                        return;
                    }
                    this.release_grids(None, e.position, e.modifiers, cx);
                    this.activate(left.target.clone(), window, cx);
                    cx.notify();
                    if left.reach_program(e.modifiers) {
                        left.screen.lock().unwrap().term.selection = None;
                        left.send(this, e, cx);
                        return;
                    }
                    let (col, row) = down.get().cell(e.position);
                    let mut current = left.screen.lock().unwrap();
                    current.select(col, row, e.click_count);
                    *left.held.borrow_mut() = Some(Selection {
                        target: left.target.clone(),
                        screen: left.screen.clone(),
                        owner: Owner::Local {
                            click: (take && e.click_count == 1 && !e.modifiers.modified())
                                .then_some(e.position),
                        },
                    });
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    use crate::commands::{Address, Destination, Popup};
                    if !this.accepts_grid(epoch, selection, &right.target) {
                        return;
                    }
                    if right.reach_program(e.modifiers) {
                        right.press(this, e, window, cx);
                        return;
                    }
                    let target = Destination::Terminal(right.target.clone());
                    this.menu_origin = None;
                    this.menu_scroll = Default::default();
                    this.popup = Some(Popup::Edit(e.position, Address::new(&this.view, target)));
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    if !this.accepts_grid(epoch, selection, &middle.target) {
                        return;
                    }
                    if middle.reach_program(e.modifiers) {
                        middle.press(this, e, window, cx);
                    } else if !middle.wanted(e.modifiers) {
                        this.paste_primary(&middle.target, window, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                this.release_missed(e, cx);
                let (button, gesture) = match e.pressed_button {
                    None if writable && !e.modifiers.shift => (MouseButton::Left, Gesture::Hover),
                    Some(pressed) => match &mut *drag_state.borrow_mut() {
                        Some(held) if held.target == selecting_target => match &mut held.owner {
                            Owner::Program(button) => (*button, Gesture::Drag),
                            Owner::Local { .. } if pressed != MouseButton::Left => return,
                            Owner::Local { click } => {
                                if !still(*click, e.position) {
                                    *click = None;
                                    let (col, row) = drag.get().cell(e.position);
                                    selecting.lock().unwrap().drag_to(col, row);
                                    cx.notify();
                                }
                                return;
                            }
                        },
                        _ => return,
                    },
                    _ => return,
                };
                if !this.accepts_grid(epoch, selection, &selecting_target) {
                    return;
                }
                let current = selecting.lock().unwrap();
                if current.scrolled_back() != 0 {
                    return;
                }
                let cell = drag.get().clamped(e.position, current.size);
                if moved_cell.get() == Some(cell) {
                    return;
                }
                let report = Mouse::button(&current, button, gesture, e.modifiers, cell);
                drop(current);
                if report.is_some_and(|report| this.report(selecting_target.clone(), report, cx)) {
                    moved_cell.set(Some(cell));
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                    if !e.modifiers.modified()
                        && this.accepts_grid(epoch, selection, &up_target)
                        && let Some(Selection {
                            target: held,
                            owner: Owner::Local { click },
                            ..
                        }) = &*up_state.borrow()
                        && *held == up_target
                        && still(*click, e.position)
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
                if let Some(Selection {
                    owner: Owner::Local { click },
                    ..
                }) = &mut *scroll_state.borrow_mut()
                {
                    *click = None;
                }
                let mut screen = scrolling.lock().unwrap();
                let mode = *screen.term.mode();
                let local = !writable
                    || screen.scrolled_back() != 0
                    || !mode.intersects(TermMode::MOUSE_MODE | TermMode::ALT_SCREEN);
                let delta = if local && matches!(e.delta, gpui::ScrollDelta::Lines(_)) {
                    delta * 3.
                } else {
                    delta
                };
                let (previous, remainder) = wheel.get();
                let owner = (screen.mouse_epoch, local);
                let total = if previous == owner && remainder.signum() == delta.signum() {
                    remainder + delta
                } else {
                    delta
                };
                wheel.set((owner, total.fract()));
                let steps = (total as i32).clamp(-32, 32);
                if steps == 0 {
                    return;
                }
                if local {
                    screen.scroll(Scroll::Delta(steps));
                    cx.notify();
                    return;
                }
                let cell = layout.clamped(e.position, screen.size);
                if let Some(report) = Mouse::wheel(&screen, steps, cell) {
                    drop(screen);
                    this.report(scroll_target.clone(), report, cx);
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
