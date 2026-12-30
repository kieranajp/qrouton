use super::*;
use gpui::{
    Animation, AnimationExt, AvailableSpace, Bounds, Keystroke, Pixels, Point, SharedString, point,
};
use std::cell::Cell;

#[derive(Clone, Default)]
pub(crate) struct MenuKey(Rc<Cell<Bounds<Pixels>>>);

#[derive(Clone)]
pub(crate) enum Placement {
    Below(MenuKey),
    Beside(MenuKey),
    Above(MenuKey),
    Pointer(Point<Pixels>),
}

impl Control {
    pub(crate) fn menu_key(mut self, key: &MenuKey) -> Self {
        self.opens_menu = true;
        self.measure_key(key)
    }
    fn measure_key(self, key: &MenuKey) -> Self {
        let bounds = key.0.clone();
        self.content(|el| {
            el.child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| ())
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
        })
    }

    pub(crate) fn submenu(self, width: f32, body: Div, scroll: &ScrollHandle) -> Self {
        let key = MenuKey::default();
        let scroll = scroll.clone();
        self.measure_key(&key).latched(true).content(|el| {
            el.child(gpui::deferred(menu_panel(
                "submenu",
                Placement::Beside(key),
                width,
                move |panel| {
                    panel
                        .track_scroll(&scroll)
                        .overflow_y_scroll()
                        .child(body.flex_none())
                },
            )))
        })
    }

    pub(crate) fn menu_row(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        Self::new(id, name.clone(), Role::MenuItem).content(|el| {
            el.w_full()
                .h(units(MENU_ROW))
                .px(units(MENU_INSET))
                .gap(units(10.))
                .justify_start()
                .min_w_0()
                .tooltip(move |_, cx| cx.new(|_| Tooltip(name.clone())).into())
        })
    }
    pub fn menu(id: impl Into<ElementId>, name: impl Into<SharedString>, item: MenuItem) -> Self {
        let name = name.into();
        Self::menu_row(id, name.clone()).content(|el| {
            let el = el.child(menu_label(name));
            match item {
                MenuItem::Destructive => el.text_color(rgb(DANGER_ON_KEY)),
                MenuItem::Action => el,
                MenuItem::Shortcut(key) => el.child(menu_meta(key)),
                MenuItem::Submenu => el.child(icon(Icon::Right, DIM).size(units(13.))),
            }
        })
    }
    pub(crate) fn menu_icon(
        id: impl Into<ElementId>,
        name: &str,
        glyph: Icon,
        item: MenuItem,
        value: Option<String>,
        enabled: bool,
    ) -> Self {
        let danger = matches!(item, MenuItem::Destructive);
        Self::menu_row(id, name.to_owned()).content(|el| {
            el.when(danger, |el| el.text_color(rgb(DANGER_ON_KEY)))
                .child(
                    icon(glyph, if danger { DANGER_ON_KEY } else { DIM })
                        .size(units(15.))
                        .when(!enabled, |ic| ic.opacity(0.40)),
                )
                .child(menu_label(name.to_owned()))
                .when_some(value, |d, s| {
                    d.child(
                        div()
                            .max_w(units(75.))
                            .truncate()
                            .text_color(rgb(DIM))
                            .child(s),
                    )
                })
                .when(matches!(item, MenuItem::Submenu), |el| {
                    el.child(icon(Icon::Right, DIM).size(units(13.)))
                })
        })
    }

    pub(crate) fn copy_value(
        id: &'static str,
        label: &'static str,
        value: &str,
        copied: bool,
    ) -> Self {
        let tail = value.char_indices().rev().nth(7).map_or(0, |(i, _)| i);
        let (prefix, end) = value.split_at(tail);
        let full = value.to_owned();
        Self::menu_row(id, format!("Copy {label} · {value}"))
            .named(format!("Copy {label}"))
            .content(|el| {
                el.h(units(46.))
                    .gap(units(12.))
                    .aria_description(full.clone())
                    .child(
                        column()
                            .flex_1()
                            .child(
                                Metrics(12., 16.)
                                    .apply(div())
                                    .text_color(rgb(DIM))
                                    .child(label),
                            )
                            .child(
                                CAPTION
                                    .apply(mono(row()))
                                    .id(label)
                                    .role(Role::Label)
                                    .aria_label(full.clone())
                                    .min_w_0()
                                    .gap_0()
                                    .text_color(rgb(BRIGHT))
                                    .child(div().min_w_0().truncate().child(prefix.to_owned()))
                                    .child(div().flex_none().child(end.to_owned())),
                            ),
                    )
                    .when(copied, |el| {
                        el.child(
                            div()
                                .id("copied")
                                .debug_selector(|| "copied".into())
                                .text_color(rgb(GREEN))
                                .child(strings::COPIED),
                        )
                    })
                    .when(!copied, |el| {
                        el.child(icon(Icon::Copy, DIM).size(units(14.)))
                    })
            })
    }
}

pub(crate) fn menu_label(text: impl Into<SharedString>) -> Div {
    div().min_w_0().flex_1().truncate().child(text.into())
}

pub(crate) fn menu_meta(text: String) -> Div {
    ROW_DETAIL
        .apply(mono(div()))
        .flex_none()
        .text_color(rgb(DIM))
        .child(text)
}

pub(crate) fn separator() -> Div {
    div()
        .mx(units(MENU_INSET))
        .my(units(GAP))
        .flex_none()
        .h(units(1.))
        .bg(gpui::white().opacity(0.1))
}

pub(crate) fn empty_menu(text: &'static str) -> Div {
    div()
        .px(units(MENU_INSET))
        .pt(units(14.))
        .pb(units(16.))
        .text_color(rgb(DIM))
        .child(text)
}

pub(crate) fn menu_list(scroll: &ScrollHandle, cap: f32) -> Stateful<Div> {
    column()
        .id("menu-list")
        .debug_selector(|| "menu-list".into())
        .max_h(units(cap))
        .flex_shrink_1()
        .track_scroll(scroll)
        .overflow_y_scroll()
}

pub(crate) fn menu_panel(
    id: &'static str,
    placement: Placement,
    width: f32,
    contents: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static,
) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            let viewport = window.viewport_size();
            let pad = pixels(window, PAD);
            let avail = viewport.map(|dim| (dim - pad * 2.).max(px(1.)));
            let width = pixels(window, width).min(avail.width);
            let panel = BODY
                .apply(column())
                .id(id)
                .debug_selector(|| id.into())
                .role(Role::Menu)
                .text_color(rgb(TEXT))
                .occlude()
                .w(width)
                .max_h(avail.height)
                .p(units(GAP))
                .rounded(units(RADIUS))
                .bg(rgb(MENU))
                .shadow(vec![
                    gpui::BoxShadow::new(px(0.), pixels(window, 18.), gpui::black().opacity(0.4))
                        .blur_radius(pixels(window, 30.)),
                    gpui::BoxShadow::new(px(0.), pixels(window, 6.), gpui::black().opacity(0.5)),
                    gpui::BoxShadow::new(px(0.), pixels(window, 5.), rgb(MENU_EDGE).into()),
                ]);
            let panel = contents(panel);
            let mut panel = if cx.reduce_motion() || matches!(placement, Placement::Beside(_)) {
                panel.into_any_element()
            } else {
                panel
                    .with_animation(
                        "menu-enter",
                        Animation::new(std::time::Duration::from_millis(220)),
                        |el, t| {
                            el.opacity(1. - (1. - t).powi(4))
                                .relative()
                                .top(units(5. * (1. - t).powi(4)))
                        },
                    )
                    .into_any_element()
            };
            let size = panel.layout_as_root(avail.map(AvailableSpace::Definite), window, cx);
            let gap = pixels(window, GAP);
            let edge = viewport.width - pad - size.width;
            let bottom = viewport.height - pad - size.height;
            let position = match placement {
                Placement::Pointer(p) => p,
                Placement::Below(key) => {
                    let b = key.0.get();
                    let x = if b.center().x > viewport.width / 2. {
                        b.right() - size.width
                    } else {
                        b.left()
                    };
                    let y = if b.bottom() + gap > bottom && b.top() > viewport.height - b.bottom() {
                        b.top() - gap - size.height
                    } else {
                        b.bottom() + gap
                    };
                    point(x, y)
                }
                Placement::Above(key) => {
                    let b = key.0.get();
                    point(b.left(), b.top() - pixels(window, 10.) - size.height)
                }
                Placement::Beside(key) => {
                    let b = key.0.get();
                    let overlap = pixels(window, 4.);
                    let x = if b.right() - overlap > edge {
                        b.left() + overlap - size.width
                    } else {
                        b.right() - overlap
                    };
                    let y = if b.top() - gap > bottom {
                        b.bottom() + gap - size.height
                    } else {
                        b.top() - gap
                    };
                    point(x, y)
                }
            };
            panel.prepaint_at(
                point(
                    position.x.min(edge).max(pad),
                    position.y.min(bottom).max(pad),
                ),
                window,
                cx,
            );
            panel
        },
        |_, mut panel, window, cx| panel.paint(window, cx),
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub(crate) fn menu_cover(
    id: &'static str,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let dismiss = Rc::new(dismiss);
    let mut cover = div().id(id).absolute().inset_0().occlude();
    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        let dismiss = dismiss.clone();
        cover = cover.on_mouse_down(button, move |_, w, cx| {
            dismiss(w, cx);
            w.prevent_default();
            cx.stop_propagation();
        });
    }
    cover
}

#[derive(Default, Clone)]
pub(crate) struct MenuFocus(Rc<RefCell<MenuState>>);

#[derive(Default)]
struct MenuState {
    items: Vec<(SharedString, FocusHandle, ElementId)>,
    entering: bool,
}

impl MenuFocus {
    pub(super) fn add(
        &self,
        name: SharedString,
        handle: FocusHandle,
        id: ElementId,
        window: &Window,
        cx: &mut App,
    ) {
        let mut menu = self.0.borrow_mut();
        if std::mem::take(&mut menu.entering) {
            let first = handle.clone();
            window.defer(cx, move |window, cx| first.focus(window, cx));
        }
        menu.items.push((name, handle, id));
    }

    pub fn enter(&self, window: &mut Window, cx: &mut App) {
        let mut menu = self.0.borrow_mut();
        if let Some((_, first, _)) = menu.items.first() {
            first.focus(window, cx);
        } else {
            menu.entering = true;
        }
    }

    pub fn focused(&self, window: &Window) -> Option<ElementId> {
        self.0
            .borrow()
            .items
            .iter()
            .find(|(_, handle, _)| handle.is_focused(window))
            .map(|(_, _, id)| id.clone())
    }

    pub fn focus(&self, id: &ElementId, window: &mut Window, cx: &mut App) {
        if let Some((_, handle, _)) = self.0.borrow().items.iter().find(|(_, _, item)| item == id) {
            handle.focus(window, cx);
        }
    }

    pub fn clear(&self) {
        self.0.borrow_mut().items.clear();
    }

    pub fn navigate(&self, stroke: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
        let items = &self.0.borrow().items;
        if items.is_empty()
            || stroke.modifiers.control
            || stroke.modifiers.alt
            || stroke.modifiers.platform
        {
            return false;
        }
        let current = items
            .iter()
            .position(|(_, focus, _)| focus.is_focused(window));
        let next = current.map_or(0, |i| (i + 1) % items.len());
        let index = match stroke.key.as_str() {
            "down" => next,
            "up" => (current.unwrap_or(0) + items.len() - 1) % items.len(),
            "home" => 0,
            "end" => items.len() - 1,
            key if key.chars().count() == 1 => {
                let key = key.to_lowercase();
                let Some(i) = (next..items.len())
                    .chain(0..next)
                    .find(|&i| items[i].0.to_lowercase().starts_with(&key))
                else {
                    return true;
                };
                i
            }
            _ => return false,
        };
        items[index].1.focus(window, cx);
        true
    }
}

impl Control {
    pub(crate) fn menu_focus(mut self, menu: &MenuFocus) -> Self {
        self.hover = None;
        self.menu = Some(menu.clone());
        self
    }
}

pub(crate) fn edit_items(
    field: bool,
    document: bool,
) -> impl Iterator<Item = (crate::commands::EditCommand, &'static str)> {
    use crate::commands::EditCommand::*;
    [
        (Cut, "Cut"),
        (Copy, strings::COPY),
        (Paste, strings::PASTE),
        (SelectAll, "Select all"),
    ]
    .into_iter()
    .filter(move |(cmd, _)| {
        if document {
            *cmd == Copy
        } else {
            field || *cmd != Cut
        }
    })
}

pub(crate) fn heading_height(index: usize) -> f32 {
    if index == 0 { 27. } else { 32. }
}
pub(crate) fn menu_heading(index: usize, name: String) -> Div {
    menu_caption()
        .flex_none()
        .px(units(MENU_INSET))
        .h(units(heading_height(index)))
        .pt(units(heading_height(index) - 22.))
        .child(name)
}

pub(crate) fn sticky_headings(
    scroll: ScrollHandle,
    groups: Vec<(f32, String)>,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let offset = -scroll.offset().y;
            let i = groups
                .iter()
                .rposition(|(y, _)| pixels(window, *y) < offset)?;
            let h = pixels(window, heading_height(i));
            let shift = groups.get(i + 1).map_or(px(0.), |(next, _)| {
                (pixels(window, *next) - offset - h).min(px(0.))
            });
            let mut header = menu_heading(i, groups[i].1.clone())
                .debug_selector(|| "sticky-heading".into())
                .bg(rgb(MENU))
                .w(bounds.size.width)
                .occlude()
                .into_any_element();
            header.prepaint_as_root(
                point(bounds.left(), bounds.top() + offset + shift),
                bounds.size.map(AvailableSpace::Definite),
                window,
                cx,
            );
            Some(header)
        },
        |_, header, window, cx| {
            if let Some(mut header) = header {
                header.paint(window, cx)
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub(crate) fn floating_menu(
    id: &'static str,
    placement: Placement,
    width: f32,
    contents: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui::deferred(
        canvas(
            move |_, w, cx| {
                let mut cover = menu_cover("dismiss", dismiss)
                    .size_full()
                    .child(menu_panel(id, placement, width, contents))
                    .into_any_element();
                cover.prepaint_as_root(
                    Default::default(),
                    w.viewport_size().map(AvailableSpace::Definite),
                    w,
                    cx,
                );
                cover
            },
            |_, mut cover, w, cx| cover.paint(w, cx),
        )
        .absolute()
        .size_full(),
    )
}
