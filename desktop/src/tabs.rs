use crate::{
    commands::{Address, Destination, EditCommand, Intent, Layer, Popup, Shortcut},
    session::{Action, View},
    strings,
    theme::*,
    ui::{self, ActionIcon, Control, KeySize, MenuItem, Tab, TabIcon},
    window::Workbench,
};
use gpui::{Context, Div, MouseButton, Role, Stateful, div, prelude::*, rgb};

fn middle_click(event: &gpui::ClickEvent) -> bool {
    matches!(event, gpui::ClickEvent::Mouse(click) if click.down.button == MouseButton::Middle && click.up.button == MouseButton::Middle)
}

pub(crate) enum Decision {
    Session(crate::session_menu::Request),
    Stop {
        id: String,
        lifetime: Option<String>,
    },
    Send {
        id: String,
        source: String,
        hash: String,
        target: crate::terminal::Target,
    },
    Discard {
        quit: bool,
    },
}

pub(crate) struct Confirmation {
    pub action: Decision,
    pub keep: gpui::FocusHandle,
    pub origin: Option<gpui::FocusHandle>,
    selection: u64,
}

impl Confirmation {
    fn lifetime<'a>(view: &'a View, id: &str) -> Option<&'a str> {
        view.panes
            .iter()
            .find(|pane| pane.target.id == id)
            .map(|pane| pane.target.lifetime.as_str())
    }

    pub fn valid(&self, workbench: &Workbench) -> bool {
        let view = &workbench.view;
        self.selection == view.selection
            && match &self.action {
                Decision::Session(req) => {
                    matches!(view.status, crate::session::State::Connected)
                        && view.chrome.sessions.iter().any(|row| row.slug == req.slug)
                }
                Decision::Stop { id, lifetime } => {
                    view.can_close(id)
                        && view.surfaces.tabs.iter().any(|tab| {
                            &tab.id == id
                                && tab.kind == "terminal"
                                && !matches!(tab.status.as_str(), "succeeded" | "failed")
                        })
                        && Self::lifetime(view, id) == lifetime.as_deref()
                }
                Decision::Send {
                    id,
                    source,
                    hash,
                    target,
                } => {
                    view.documents
                        .get(id)
                        .is_some_and(|doc| &doc.source == source && &doc.hash == hash)
                        && workbench.review_enabled(
                            id,
                            hash,
                            &crate::document::Op::Send(Some(target.clone())),
                        )
                }
                Decision::Discard { .. } => true,
            }
    }
}

impl Workbench {
    pub(crate) fn confirm_action(&mut self, action: Decision, cx: &mut Context<Self>) {
        self.popup = None;
        self.confirm = Some(Confirmation {
            keep: cx.focus_handle().tab_stop(true),
            origin: None,
            selection: self.view.selection,
            action,
        });
        cx.notify();
    }
}

pub(crate) struct TabName<'a> {
    pub badge: &'a str,
    caption: String,
    pub full: String,
}

impl TabName<'_> {
    fn icon(&self, tab: &qrouton_rpc::v1::Tab) -> TabIcon {
        if !self.badge.is_empty() {
            TabIcon::Badge(self.badge.to_owned())
        } else {
            match (tab.kind.as_str(), tab.status.as_str()) {
                ("overview", _) => TabIcon::Tree,
                (_, "failed") => TabIcon::Failed,
                (_, "waiting") => TabIcon::Waiting,
                ("terminal", "succeeded") => TabIcon::Done,
                ("terminal", _) if tab.icon == "shell" => TabIcon::Shell,
                ("terminal", "running") => TabIcon::Working,
                _ => TabIcon::Document,
            }
        }
    }
}

pub(crate) fn tab_name<'a>(view: &'a View, tab: &'a qrouton_rpc::v1::Tab) -> TabName<'a> {
    let doc = view.documents.get(&tab.id);
    let meta = doc.and_then(|doc| {
        view.chrome
            .documents
            .iter()
            .chain(
                view.chrome
                    .repository_documents
                    .iter()
                    .flat_map(|repo| &repo.documents),
            )
            .find(|entry| {
                !entry.path.is_empty() && (entry.path == doc.source || entry.path == doc.path)
            })
    });
    let badge = if tab.badge.is_empty() {
        meta.map_or("", |entry| entry.id.as_str())
    } else {
        &tab.badge
    };
    let name = meta
        .map(|entry| entry.name.as_str())
        .filter(|name| !name.is_empty())
        .or_else(|| (!tab.label.is_empty()).then_some(tab.label.as_str()))
        .or_else(|| {
            doc.and_then(|doc| {
                let path = if doc.source.is_empty() {
                    &doc.path
                } else {
                    &doc.source
                };
                path.rsplit('/').next()
            })
        })
        .unwrap_or_default();
    let caption = document_caption(name, badge);
    let full = if badge.is_empty() || caption == badge {
        caption.clone()
    } else {
        format!("{badge} {caption}")
    };
    TabName {
        badge,
        caption,
        full,
    }
}

pub(crate) fn document_caption(name: &str, badge: &str) -> String {
    if badge.is_empty() {
        name.to_owned()
    } else {
        let file = name.rsplit_once('.').filter(|(_, ext)| {
            ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
        });
        let name = file
            .and_then(|(stem, _)| stem.rsplit('/').next())
            .unwrap_or(name);
        let title = name
            .split_at_checked(badge.len())
            .filter(|(prefix, _)| prefix.eq_ignore_ascii_case(badge))
            .and_then(|(_, rest)| rest.strip_prefix(['-', '_', '.', ' ']))
            .unwrap_or(name);
        if name.eq_ignore_ascii_case(badge) {
            badge.to_owned()
        } else if file.is_some() {
            artifact_title(title)
        } else {
            title.to_owned()
        }
    }
}

fn artifact_title(stem: &str) -> String {
    let slug = stem
        .get(..11)
        .filter(|date| {
            date.bytes().enumerate().all(|(i, c)| {
                if matches!(i, 4 | 7 | 10) {
                    c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
        })
        .map_or(stem, |_| &stem[11..]);
    let mut words = slug.replace('-', " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    words
}

struct TabDrag {
    source: String,
    session: Address,
    owner: gpui::EntityId,
}

struct Preview(String);

impl Render for Preview {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        menu_caption()
            .bg(rgb(MENU))
            .p_2()
            .rounded_sm()
            .max_w(units(230.))
            .truncate()
            .child(self.0.clone())
    }
}

#[derive(Default)]
pub(crate) struct Strip {
    visible: Vec<usize>,
    shell_label: bool,
    compact_overview: bool,
}

impl Strip {
    fn drop_index(&self, view: &View, source: &str, target: &str) -> Option<i32> {
        let slot = |id: &str| {
            self.visible.iter().position(|&i| {
                let tab = &view.surfaces.tabs[i];
                !tab.pinned && tab.id == id
            })
        };
        let from = self.visible[slot(source)?];
        let onto = slot(target)?;
        if source == target {
            return None;
        }
        let predecessor = self
            .visible
            .iter()
            .copied()
            .filter(|&i| i != from)
            .nth(onto.checked_sub(1)?)?;
        Some((predecessor + usize::from(predecessor < from)) as i32)
    }

    pub fn layout(view: &View, width: f32) -> Self {
        let tabs = &view.surfaces.tabs;
        let selected = view.selected_tab();
        let first = if tabs.iter().any(|t| t.pinned) {
            TAB_MIN
        } else {
            TAB_MIN + KEY_SMALL
        };
        let long_selection = tabs
            .iter()
            .any(|t| !t.pinned && Some(t.id.as_str()) == selected && t.label.chars().count() > 16);
        let shell_label = width >= 500.;
        let fits = |count: usize| {
            let menu = ui::tab_menu_width(tabs.len().saturating_sub(count));
            let others = count.saturating_sub(1) as f32 * (TAB_MIN + KEY_SMALL + TAB_GAP);
            let shell = if shell_label { 74. } else { KEY_SMALL };
            let reserve = if long_selection && count > 2 {
                TAB_CAPTION_MAX - 56.
            } else {
                0.
            };
            first + others + reserve + menu + shell + PAD + TAB_CONTROL_GAP * 2. <= width
        };
        let limit = (2..=tabs.len().min(5))
            .rev()
            .find(|&n| fits(n))
            .unwrap_or(2);
        let mut visible: Vec<_> = (0..tabs.len().min(limit)).collect();
        if let Some(index) = tabs
            .iter()
            .position(|tab| Some(tab.id.as_str()) == selected)
            && index >= limit
        {
            visible[limit - 1] = index;
        }
        Self {
            visible,
            shell_label,
            compact_overview: !fits(tabs.len().min(2)),
        }
    }
}

impl Workbench {
    pub(crate) fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut strip = row()
            .id("tabs")
            .debug_selector(|| "tabs".to_owned())
            .role(Role::TabList)
            .gap(units(TAB_GAP))
            .h(units(TAB_HEIGHT))
            .min_w_0()
            .flex_1()
            .overflow_hidden();
        let tabs = &self.view.surfaces.tabs;
        for &index in &self.strip.visible {
            let tab = &tabs[index];
            let id = tab.id.clone();
            let selected = self.view.selected_tab() == Some(&id);
            let held = self
                .reader
                .query(|ws| ws.comparison(&self.view) == Some(&id));
            let name = tab_name(&self.view, tab);
            let icon = name.icon(tab);
            let caption = if (tab.pinned && self.strip.compact_overview)
                || (!name.badge.is_empty() && name.caption == name.badge)
            {
                String::new()
            } else if self
                .view
                .documents
                .get(&id)
                .is_some_and(|d| d.format == "diff")
            {
                "Diff".into()
            } else {
                name.caption
            };
            let label = Control::tab(
                id.clone(),
                Tab {
                    name: format!("{} {}", name.full, tab.status)
                        .trim_end()
                        .to_owned(),
                    caption,
                    selected,
                    terminal: tab.kind == "terminal",
                    held,
                    icon,
                },
            );
            let movable = !tab.pinned && self.command_allowed(Shortcut::TabMenu);
            let label = if movable {
                let payload = TabDrag {
                    source: id.clone(),
                    session: Address::new(&self.view, Destination::Blocked),
                    owner: cx.entity_id(),
                };
                let title = name.full.clone();
                label.content(|el| {
                    el.on_drag(payload, move |_, _, _, cx| {
                        cx.new(|_| Preview(title.clone()))
                    })
                })
            } else {
                label
            };
            let menu_id = id.clone();
            let label = self
                .bind(label, Intent::Select(id.clone()), cx)
                .on_context(
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        window.prevent_default();
                        this.menu_origin = None;
                        this.menu_point = Some(event.position);
                        this.focus.focus(window, cx);
                        this.run(Intent::TabMenu(menu_id.clone()), window, cx);
                    }),
                );
            let close = self.view.can_close(&id).then(|| {
                let close = Control::icon(
                    format!("close-{id}"),
                    "Close tab",
                    ActionIcon::CloseTab,
                    None,
                );
                let close = if selected {
                    close
                } else {
                    close.named(format!("Close {}", name.full))
                };
                self.bind(close, Intent::Close(id.clone()), cx)
            });
            let group = ui::tab_group(format!("tab-{id}"), label, close);
            let group = if movable {
                let middle = id.clone();
                let over = id.clone();
                group
                    .on_aux_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            if middle_click(event) && this.command_allowed(Shortcut::TabMenu) {
                                this.run(Intent::Close(middle.clone()), window, cx);
                                if let Some(dialog) = &this.confirm {
                                    dialog.keep.focus(window, cx);
                                }
                            }
                        }),
                    )
                    .drag_over::<TabDrag>(move |style, drag, _, _| {
                        if drag.source != over {
                            style.bg(rgb(EDGE)).border_1().border_color(rgb(BLUE))
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |this, drag: &TabDrag, window, cx| {
                        if drag.owner == cx.entity_id()
                            && drag.session.current_session(&this.view)
                            && this.command_allowed(Shortcut::TabMenu)
                            && let Some(to) = this.strip.drop_index(&this.view, &drag.source, &id)
                        {
                            this.run(Intent::Move(drag.source.clone(), to), window, cx);
                        }
                    }))
            } else {
                group
            };
            strip = strip.child(group);
        }
        let hidden = tabs.len() - self.strip.visible.len();
        crate::frame::header(tab_header())
            .gap(units(TAB_CONTROL_GAP))
            .child(strip)
            .child(self.bind(
                Control::tab_menu(hidden).latched(matches!(self.popup, Some(Popup::Tabs(_)))),
                Intent::TabMenu(self.view.selected_tab().unwrap_or_default().into()),
                cx,
            ))
            .child(
                self.bind(
                    Control::icon(
                        "shell",
                        strings::NEW_SHELL,
                        ActionIcon::NewShell,
                        self.strip.shell_label.then_some("Shell"),
                    )
                    .size(KeySize::Small),
                    Intent::NewShell,
                    cx,
                ),
            )
            .when(!self.separate_frame(), |d| {
                d.children(self.frame_buttons(false, cx))
            })
    }
    pub(crate) fn close_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        self.popup = None;
        if self.view.can_close(id)
            && let Some(tab) = self.view.surfaces.tabs.iter().find(|t| t.id == id)
        {
            if tab.kind == "terminal" && !matches!(tab.status.as_str(), "succeeded" | "failed") {
                self.confirm_action(
                    Decision::Stop {
                        id: id.into(),
                        lifetime: Confirmation::lifetime(&self.view, id).map(str::to_owned),
                    },
                    cx,
                );
            } else {
                if self.view.selected_tab() == Some(id) {
                    self.dismiss(cx);
                }
                self.dispatch(Action::Close(id.into()), cx);
            }
        }
        cx.notify();
    }
    fn tab_menu(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let mut menu = column();
        let tabs = &self.view.surfaces.tabs;
        let overflowing = tabs.len() > self.strip.visible.len();
        for (in_strip, heading) in [(false, "Also open"), (true, "In tab strip")] {
            if overflowing {
                menu = menu.child(menu_caption().px_2().py_1().child(heading));
            }
            for (i, tab) in tabs.iter().enumerate() {
                if self.strip.visible.contains(&i) != in_strip {
                    continue;
                }
                let name = tab_name(&self.view, tab);
                let icon = name.icon(tab);
                let caption = if name.caption == name.badge {
                    String::new()
                } else {
                    name.caption
                };
                let id = tab.id.clone();
                let select = self.bind_in(
                    Layer::Menu,
                    Control::menu_tab(
                        format!("menu-{id}"),
                        name.full.clone(),
                        caption,
                        icon,
                        tab.status.clone(),
                    ),
                    Intent::Select(id.clone()),
                    cx,
                );
                let mut entry = row()
                    .id(format!("menu-row-{id}"))
                    .group("menu-tab")
                    .gap_0()
                    .w_full()
                    .flex_none()
                    .child(select);
                if self.view.can_close(&id) {
                    let close = Control::icon(
                        format!("menu-close-{id}"),
                        "Close tab",
                        ActionIcon::CloseTab,
                        None,
                    )
                    .named(format!("Close {}", name.full))
                    .content(|el| {
                        el.opacity(0.)
                            .group_hover("menu-tab", |el| el.opacity(1.))
                            .focus(|el| el.opacity(1.))
                    });
                    let session = Address::new(&self.view, Destination::Blocked);
                    let close = self
                        .bind_in(Layer::Menu, close, Intent::Close(id.clone()), cx)
                        .menu_accessory();
                    entry = entry.child(close).on_aux_click(cx.listener(
                        move |this, event: &gpui::ClickEvent, window, cx| {
                            if middle_click(event)
                                && matches!(this.popup, Some(Popup::Tabs(_)))
                                && this.layer() == Layer::Menu
                                && session.current_session(&this.view)
                            {
                                cx.stop_propagation();
                                this.run(Intent::Close(id.clone()), window, cx);
                                if let Some(dialog) = &this.confirm {
                                    dialog.keep.focus(window, cx);
                                }
                            }
                        },
                    ));
                }
                menu = menu.child(entry);
            }
        }
        if self.view.can_close(id)
            && let Some(index) = tabs.iter().position(|t| t.id == id)
        {
            menu = menu.child(
                menu_caption()
                    .mt_2()
                    .pt_2()
                    .px_2()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .child(tab_name(&self.view, &tabs[index]).full),
            );
            menu = menu.child(self.bind_in(
                Layer::Menu,
                Control::menu("close", "Close tab", MenuItem::Destructive),
                Intent::Close(id.into()),
                cx,
            ));
        }
        menu
    }
    pub(crate) fn modal(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let cover = ui::scrim().id("modal").px_3().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                if this.confirm.is_some() || this.switching.is_none() && !this.composing() {
                    if this.confirm.is_some() {
                        this.keep_open(window, cx);
                    } else {
                        this.dismiss(cx);
                    }
                }
            }),
        );
        if let Some(confirm) = &self.confirm {
            let prompt = match &confirm.action {
                Decision::Session(req) => req.prompt(
                    &self
                        .view
                        .chrome
                        .sessions
                        .iter()
                        .find(|row| row.slug == req.slug)?
                        .name,
                ),
                Decision::Stop { id, .. } => {
                    let tab = self.view.surfaces.tabs.iter().find(|t| &t.id == id)?;
                    ui::Prompt::stop(&tab.label)
                }
                Decision::Discard { quit } => ui::Prompt {
                    title: strings::DISCARD_ANSWERS.into(),
                    detail: strings::DISCARD_ANSWERS_DETAIL,
                    id: "discard",
                    action: if *quit {
                        strings::DISCARD_QUIT
                    } else {
                        strings::DISCARD_CLOSE
                    },
                    safe: strings::KEEP_EDITING,
                },
                Decision::Send { target, .. } => ui::Prompt {
                    title: strings::CONFIRM_SEND.into(),
                    detail: if target.generation == 0 {
                        strings::TAKE_AND_SEND_DETAIL
                    } else {
                        strings::SEND_DETAIL
                    },
                    id: "confirm-send",
                    action: strings::SEND,
                    safe: strings::CANCEL,
                },
            };
            return Some(cover.items_center().child(ui::confirmation(
                prompt,
                match &confirm.action {
                    Decision::Session(req) => req.warning(),
                    _ => None,
                },
                |action| self.bind_in(Layer::Confirm, action, Intent::Confirm, cx),
                |keep| self.bind_in(Layer::Confirm, keep.track(&confirm.keep), Intent::Keep, cx),
            )));
        }
        if let Some(model) = self.editor.switcher() {
            return Some(
                cover
                    .items_start()
                    .pt(units((self.height - 600.).clamp(8., 84.)))
                    .pb(units(8.))
                    .child(self.chooser(model, cx)),
            );
        }
        if self.switching.is_some() {
            return Some(
                cover
                    .bg(gpui::transparent_black())
                    .items_start()
                    .pt_2()
                    .when_some(self.opening_label(), |cover, label| {
                        cover.child(
                            menu_caption()
                                .id("opening")
                                .role(Role::Status)
                                .aria_label(strings::SESSIONS)
                                .aria_value(label.clone())
                                .bg(rgb(MENU))
                                .shadow_md()
                                .p_2()
                                .rounded_md()
                                .truncate()
                                .child(label),
                        )
                    }),
            );
        }
        None
    }
    pub(crate) fn submenu(
        &self,
        child: &crate::commands::Submenu,
        width: f32,
        flip: bool,
        body: Div,
    ) -> Div {
        use gpui::Anchor;
        div()
            .absolute()
            .top(units(-6.))
            .when(flip, |d| d.left(units(8.)))
            .when(!flip, |d| d.right(units(8.)))
            .child(gpui::deferred(
                gpui::anchored()
                    .anchor(if flip {
                        Anchor::TopRight
                    } else {
                        Anchor::TopLeft
                    })
                    .snap_to_window()
                    .child(
                        ui::menu_panel("submenu")
                            .debug_selector(|| "submenu".into())
                            .track_scroll(&child.scroll)
                            .overflow_y_scroll()
                            .occlude()
                            .w(units(width.min((self.width - 16.).max(0.))))
                            .max_h(units(self.height * 0.65))
                            .child(body.flex_none()),
                    ),
            ))
    }
    pub(crate) fn popover(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.menu_focus.clear();
        let popup = self.popup.as_ref()?;
        if let Some(child) = popup.child() {
            child.focus.clear();
        }
        let anchor = self.menu_point.unwrap_or_default();
        let x = f32::from(anchor.x) / self.view.scale();
        let y = f32::from(anchor.y) / self.view.scale();
        let header = self.agent_header() + if self.separate_frame() { 38. } else { 0. };
        let height = (self.height - header - GAP).max(0.).min(self.height * 0.65);
        let mut panel = ui::menu_panel("popover")
            .debug_selector(|| "popover".to_owned())
            .track_scroll(&self.menu_scroll)
            .occlude()
            .absolute()
            .max_w(units((self.width - 16.).max(0.)))
            .max_h(units(height))
            .overflow_y_scroll();
        panel = match popup {
            Popup::Session(slug, _) => panel
                .left(units(x.min(self.width - 214.).max(8.)))
                .top(units(y.min((self.height - 188.).max(0.))))
                .w(units(206.))
                .child(self.session_menu(slug, x, cx).flex_none()),
            Popup::Docs(_) | Popup::Identity => {
                let (left, width, body) = if matches!(popup, Popup::Identity) {
                    (
                        self.rail_width() + self.title_margin(),
                        262.,
                        self.identity_menu(cx),
                    )
                } else {
                    let left = self.documents_left();
                    (
                        left,
                        crate::overview::DOC_MENU_WIDTH,
                        self.document_menu(cx),
                    )
                };
                panel
                    .left(units(left.min(self.width - width - 8.).max(8.)))
                    .w(units(width))
                    .when(self.stacked(), |d| {
                        let bottom = self.agent_height() + GAP;
                        d.bottom(units(bottom))
                            .max_h(units((self.height - bottom - GAP).max(0.)))
                    })
                    .when(!self.stacked(), |d| d.top(units(header)))
                    .child(body.flex_none())
            }
            Popup::Tabs(id) => panel
                .left(units((x - 220.).min(self.width - 328.).max(8.)))
                .top(units(
                    y.max(header).min((self.height - height - GAP).max(0.)),
                ))
                .w(units(320.))
                .child(self.tab_menu(id, cx).flex_none()),
            Popup::Document { id, .. } => {
                let split = if self.reader.query(|ws| ws.kept(id)) {
                    strings::REMOVE_COMPARISON
                } else {
                    strings::KEEP_BESIDE
                };
                panel
                    .w(units(244.))
                    .left(units((x - 224.).min(self.width - 252.).max(8.)))
                    .top(units((y + 18.).min((self.height - 90.).max(0.))))
                    .child(self.bind_in(
                        Layer::Menu,
                        Control::menu("compare", split, MenuItem::Action),
                        Intent::Compare(id.clone()),
                        cx,
                    ))
                    .child(self.bind_in(
                        Layer::Menu,
                        Control::menu("copy-document", strings::COPY_DOCUMENT, MenuItem::Action),
                        Intent::Copy(id.clone()),
                        cx,
                    ))
            }
            Popup::Info(title, text) => panel
                .top(units(header))
                .left(units(((self.width - 320.) / 2.).max(8.)))
                .w(units(320.))
                .role(Role::Dialog)
                .aria_label(*title)
                .p_4()
                .gap_3()
                .child(heading(DIALOG_TITLE).child(*title))
                .child(text.clone())
                .child(self.bind_in(
                    Layer::Menu,
                    Control::button("dismiss-info", "OK", ui::Button::Primary),
                    Intent::DismissInfo,
                    cx,
                )),
            Popup::App => {
                let terminal = self.menu_origin.is_none()
                    && matches!(self.address().destination, Destination::Terminal(_));
                panel = panel
                    .top(units(header))
                    .left(units((x - 16.).min(self.width - 284.).max(8.)))
                    .w(units(276.));
                use crate::session::Zoom;
                for (id, label, cmd) in [
                    ("switch-menu", "Switch session…", Shortcut::Switch),
                    ("settings", "Settings…", Shortcut::Settings),
                    (
                        "session-actions",
                        "Session actions…",
                        Shortcut::SessionActions,
                    ),
                    ("fullscreen", "Full screen", Shortcut::FullScreen),
                    ("zoom-in", "Zoom in", Shortcut::Scale(Zoom::In)),
                    ("zoom-out", "Zoom out", Shortcut::Scale(Zoom::Out)),
                    ("zoom-reset", "Actual size", Shortcut::Scale(Zoom::Reset)),
                    ("about", "About qrouton", Shortcut::About),
                    ("quit", strings::QUIT, Shortcut::Quit),
                ] {
                    if matches!(cmd, Shortcut::About | Shortcut::Scale(Zoom::In)) {
                        panel = panel.child(div().flex_none().h(units(8.)));
                    }
                    let control =
                        Control::menu(id, label, MenuItem::Shortcut(cmd.hint(terminal, false)));
                    let item = if let Some(intent) = self.resolve(cmd) {
                        self.bind_in(Layer::Menu, control, intent, cx)
                    } else {
                        control.disabled()
                    };
                    panel = panel.child(item);
                }
                panel
            }
            Popup::Edit(p, at) => {
                let mut menu = column();
                let terminal = matches!(at.destination, Destination::Terminal(_));
                for (cmd, label) in [
                    (EditCommand::Copy, strings::COPY),
                    (EditCommand::Cut, "Cut"),
                    (EditCommand::Paste, strings::PASTE),
                    (EditCommand::SelectAll, "Select all"),
                    (EditCommand::Undo, "Undo"),
                    (EditCommand::Redo, "Redo"),
                ] {
                    if matches!(at.destination, Destination::Document(_))
                        && !matches!(cmd, EditCommand::Copy | EditCommand::SelectAll)
                    {
                        continue;
                    }
                    if terminal && !matches!(cmd, EditCommand::Copy | EditCommand::Paste) {
                        continue;
                    }
                    let address = at.clone();
                    let hint = if self.can_edit(at, cmd) {
                        Shortcut::Edit(cmd).hint(terminal, cfg!(target_os = "macos"))
                    } else if terminal && cmd == EditCommand::Paste {
                        "Needs control".into()
                    } else {
                        strings::UNAVAILABLE.into()
                    };
                    menu = menu.child(self.bind_in(
                        Layer::Menu,
                        Control::menu(label, label, MenuItem::Shortcut(hint)),
                        Intent::Edit(address, cmd),
                        cx,
                    ));
                }
                panel
                    .left(units(
                        (f32::from(p.x) / self.view.scale())
                            .min(self.width - 228.)
                            .max(4.),
                    ))
                    .top(units(
                        (f32::from(p.y) / self.view.scale())
                            .min(self.height - 196.)
                            .max(4.),
                    ))
                    .max_h(units((self.height - 8.).clamp(0., 188.)))
                    .w(units(220.))
                    .child(menu)
            }
        };
        Some(
            div()
                .id("dismiss-menu")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_popup(window, cx)),
                )
                .child(panel),
        )
    }
}

#[test]
fn hidden_tabs_keep_their_order_across_visible_drops() {
    let mut view = View::default();
    view.surfaces.tabs = (0..5)
        .map(|i| qrouton_rpc::v1::Tab {
            id: i.to_string(),
            pinned: i == 0,
            ..Default::default()
        })
        .collect();
    let strip = Strip {
        visible: vec![0, 2, 4],
        ..Default::default()
    };
    assert_eq!(strip.drop_index(&view, "4", "2"), Some(1));
    assert_eq!(strip.drop_index(&view, "2", "4"), Some(4));
    for (from, to) in [
        ("0", "2"),
        ("2", "0"),
        ("1", "2"),
        ("2", "3"),
        ("2", "2"),
        ("4", "5"),
    ] {
        assert!(strip.drop_index(&view, from, to).is_none());
    }
}
