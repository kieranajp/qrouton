use crate::{
    commands::{Destination, EditCommand, Intent, Layer, Popup},
    session::{Action, View},
    strings,
    theme::*,
    ui::{self, ActionIcon, Control, KeySize, MenuItem, Status, Tab, TabIcon, Tone},
    window::Workbench,
};
use gpui::{Context, Div, MouseButton, Role, Stateful, div, prelude::*, px, rgb, rgba};

pub(crate) struct Confirmation {
    pub id: String,
    pub keep: gpui::FocusHandle,
    pub origin: Option<gpui::FocusHandle>,
    lifetime: Option<String>,
}

impl Confirmation {
    fn lifetime<'a>(view: &'a View, id: &str) -> Option<&'a str> {
        view.panes
            .iter()
            .find(|pane| pane.target.id == id)
            .map(|pane| pane.target.lifetime.as_str())
    }

    pub fn valid(&self, view: &View) -> bool {
        view.can_close(&self.id)
            && view
                .surfaces
                .tabs
                .iter()
                .any(|tab| tab.id == self.id && tab.kind == "terminal")
            && Self::lifetime(view, &self.id) == self.lifetime.as_deref()
    }
}

fn tab_name(tab: &qrouton_rpc::v1::Tab) -> String {
    if tab.badge.is_empty() || tab.label.starts_with(&tab.badge) {
        tab.label.clone()
    } else {
        format!("{} {}", tab.badge, tab.label)
    }
}

#[derive(Default)]
pub(crate) struct Strip {
    visible: Vec<usize>,
    shell_label: bool,
    hidden_failure: bool,
    compact_overview: bool,
}

impl Strip {
    pub fn layout(view: &View, width: f32) -> Self {
        let tabs = &view.surfaces.tabs;
        let shell_label = width >= 500.;
        let shell = if shell_label { 74. } else { KEY_SMALL };
        let menu = 42. + 8. * tabs.len().max(1).ilog10() as f32;
        let close = if view.selected_tab().is_some_and(|id| view.can_close(id)) {
            KEY_SMALL
        } else {
            0.
        };
        let space = width - PAD - MAIN_GAP * 2. - shell - menu - close;
        let limit = ((space + TAB_GAP) / (TAB_MIN + TAB_GAP))
            .floor()
            .clamp(2., 5.) as usize;
        let selected = view.selected_tab();
        let essential = |i: &usize| tabs[*i].pinned || Some(tabs[*i].id.as_str()) == selected;
        let failed = |i: &usize| tabs[*i].status == "failed";
        let all = 0..tabs.len();
        let rest = all.clone().filter(|i| !essential(i));
        let mut visible: Vec<_> = all
            .clone()
            .filter(essential)
            .chain(rest.clone().filter(failed))
            .chain(rest.filter(|i| !failed(i)))
            .take(limit)
            .collect();
        let hidden_failure = all.filter(failed).any(|i| !visible.contains(&i));
        visible.sort_unstable();
        Self {
            visible,
            shell_label,
            hidden_failure,
            compact_overview: space < TAB_MIN * 2. + TAB_GAP,
        }
    }
}

impl Workbench {
    pub(crate) fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut strip = row()
            .id("tabs")
            .debug_selector(|| "tabs".to_owned())
            .role(Role::TabList)
            .gap(px(TAB_GAP))
            .h(px(TAB_HEIGHT))
            .min_w_0()
            .flex_1()
            .overflow_hidden();
        let tabs = &self.view.surfaces.tabs;
        for &index in &self.strip.visible {
            let tab = &tabs[index];
            let id = tab.id.clone();
            let selected = self.view.selected_tab() == Some(&id);
            let held = self.workspace.comparison(&self.view) == Some(&id);
            let icon = if !tab.badge.is_empty() {
                TabIcon::Badge(tab.badge.clone())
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
            };

            let caption = if tab.pinned && self.strip.compact_overview {
                String::new()
            } else if self
                .view
                .documents
                .get(&id)
                .is_some_and(|d| d.format == "diff")
            {
                "Diff".into()
            } else if !tab.artifact.is_empty() && tab.artifact != "NOTE" {
                sentence(&tab.artifact)
            } else {
                tab.label.clone()
            };
            let status = match tab.status.as_str() {
                "failed" => Some(Status(tab.status.clone(), Tone::Failure)),
                "waiting" => Some(Status(tab.status.clone(), Tone::Warning)),
                _ => None,
            };
            let label = Control::tab(
                id.clone(),
                Tab {
                    name: format!("{} {}", tab_name(tab), tab.status)
                        .trim_end()
                        .to_owned(),
                    caption,
                    selected,
                    terminal: tab.kind == "terminal",
                    held,
                    icon,
                    status,
                },
            );
            let menu_id = id.clone();
            let label = self
                .bind(label, Intent::Select(id.clone()), cx)
                .on_context(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.run(Intent::TabMenu(menu_id.clone()), cx);
                }));
            let close = (selected && self.view.can_close(&id)).then(|| {
                self.bind(
                    Control::icon(
                        format!("close-{id}"),
                        "Close tab",
                        ActionIcon::CloseTab,
                        None,
                    ),
                    Intent::Close(id.clone()),
                    cx,
                )
            });
            strip = strip.child(ui::tab_group(format!("tab-{id}"), label, close));
        }
        let hidden = tabs.len() - self.strip.visible.len();
        tab_header()
            .gap(px(MAIN_GAP))
            .child(strip)
            .child(
                self.bind(
                    Control::tab_menu(hidden, self.strip.hidden_failure)
                        .latched(matches!(self.popup, Some(Popup::Tabs(_)))),
                    Intent::TabMenu(self.view.selected_tab().unwrap_or_default().into()),
                    cx,
                ),
            )
            .child(
                self.bind(
                    Control::icon(
                        "shell",
                        "New shell",
                        ActionIcon::NewShell,
                        self.strip.shell_label.then_some("Shell"),
                    )
                    .size(KeySize::Small),
                    Intent::NewShell,
                    cx,
                ),
            )
    }
    pub(crate) fn close_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        self.popup = None;
        if self.view.can_close(id)
            && let Some(tab) = self.view.surfaces.tabs.iter().find(|t| t.id == id)
        {
            if tab.kind == "terminal" && !matches!(tab.status.as_str(), "succeeded" | "failed") {
                self.confirm = Some(Confirmation {
                    id: id.into(),
                    keep: cx.focus_handle().tab_stop(true),
                    origin: None,
                    lifetime: Confirmation::lifetime(&self.view, id).map(str::to_owned),
                });
            } else {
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
                let tone = if tab.status == "failed" {
                    Tone::Failure
                } else {
                    Tone::Quiet
                };
                menu = menu.child(self.bind_in(
                    Layer::Menu,
                    Control::menu(
                        format!("menu-{}", tab.id),
                        tab_name(tab),
                        MenuItem::Detail(Status(tab.status.clone(), tone)),
                    ),
                    Intent::Select(tab.id.clone()),
                    cx,
                ));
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
                    .child(tab_name(&tabs[index])),
            );
            for (to, label) in [
                (index.saturating_sub(1), "Move left"),
                (index + 1, "Move right"),
            ] {
                if to > 0 && to < tabs.len() {
                    menu = menu.child(self.bind_in(
                        Layer::Menu,
                        Control::menu(label, label, MenuItem::Action),
                        Intent::Move(id.into(), to as i32),
                        cx,
                    ));
                }
            }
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
        let cover = div()
            .id("modal")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(SCRIM))
            .flex()
            .justify_center()
            .px_3()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.switching.is_none() && !this.composing() {
                        if this.confirm.is_some() {
                            this.keep_open(window, cx);
                        } else {
                            this.dismiss(cx);
                        }
                    }
                }),
            );
        if let Some(model) = self.editor.switcher() {
            return Some(
                cover
                    .items_start()
                    .pt(px((self.height - 600.).clamp(8., 84.)))
                    .pb(px(8.))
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
        let confirm = self.confirm.as_ref()?;
        let tab = self
            .view
            .surfaces
            .tabs
            .iter()
            .find(|t| t.id == confirm.id)?;
        Some(cover.items_center().child(ui::terminal_confirmation(
            &tab.label,
            |stop| self.bind_in(Layer::Confirm, stop, Intent::Stop(tab.id.clone()), cx),
            |keep| self.bind_in(Layer::Confirm, keep.track(&confirm.keep), Intent::Keep, cx),
        )))
    }
    pub(crate) fn popover(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let popup = self.popup.as_ref()?;
        let mut panel = column()
            .id("popover")
            .debug_selector(|| "popover".to_owned())
            .track_scroll(&self.menu_scroll)
            .role(Role::Menu)
            .occlude()
            .absolute()
            .shadow_xl()
            .border_1()
            .border_color(rgb(EDGE))
            .rounded(px(8.))
            .p(px(6.))
            .max_w(px((self.width - 16.).max(0.)))
            .max_h(px((self.height - HEADER - GAP)
                .max(0.)
                .min(self.height * 0.65)))
            .overflow_y_scroll()
            .bg(rgb(MENU));
        panel = match popup {
            Popup::Docs => panel
                .left(px((self.rail_width() + self.agent_width() - 306.).max(8.)))
                .w(px(294.))
                .when(self.stacked(), |d| {
                    let bottom = self.agent_height() + GAP;
                    d.bottom(px(bottom))
                        .max_h(px((self.height - bottom - GAP).max(0.)))
                })
                .when(!self.stacked(), |d| d.top(px(HEADER)))
                .child(self.documents(Layer::Menu, cx).flex_none()),
            Popup::Tabs(id) => panel
                .right(px(16.))
                .top(px(HEADER))
                .w(px(320.))
                .child(self.tab_menu(id, cx).flex_none()),
            Popup::App => panel
                .top(px(HEADER))
                .left(px(8.))
                .w(px(232.))
                .child(self.bind_in(
                    Layer::Menu,
                    Control::menu("settings", "Settings in Wails", MenuItem::Action),
                    Intent::Fallback,
                    cx,
                ))
                .child(self.bind_in(
                    Layer::Menu,
                    Control::menu("quit", strings::QUIT, MenuItem::Action),
                    Intent::Quit,
                    cx,
                ))
                .child(
                    menu_caption()
                        .px_2()
                        .py_1()
                        .child("Agents, shells and tabs keep running."),
                ),
            Popup::Edit(p, at) => {
                let mut menu = column();
                let terminal = matches!(at.destination, Destination::Terminal(_));
                for (cmd, label, key) in [
                    (EditCommand::Copy, "Copy", "C"),
                    (EditCommand::Cut, "Cut", "X"),
                    (EditCommand::Paste, "Paste", "V"),
                    (EditCommand::SelectAll, "Select all", "A"),
                    (EditCommand::Undo, "Undo", "Z"),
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
                    let prefix = if cfg!(target_os = "macos") {
                        "⌘"
                    } else if terminal {
                        "Ctrl+Shift+"
                    } else {
                        "Ctrl+"
                    };
                    let hint = if self.can_edit(at, cmd) {
                        format!("{prefix}{key}")
                    } else {
                        "Unavailable".into()
                    };
                    menu = menu.child(self.bind_in(
                        Layer::Menu,
                        Control::menu(label, label, MenuItem::Shortcut(hint)),
                        Intent::Edit(address, cmd),
                        cx,
                    ));
                }
                panel
                    .left(p.x.min(px(self.width - 228.)).max(px(4.)))
                    .top(p.y.min(px(self.height - 180.)).max(px(4.)))
                    .max_h(px((self.height - 8.).clamp(0., 172.)))
                    .w(px(220.))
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
                    cx.listener(|this, _, _, cx| {
                        this.popup = None;
                        cx.notify();
                    }),
                )
                .child(panel),
        )
    }
}
