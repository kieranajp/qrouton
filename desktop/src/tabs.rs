use crate::{
    commands::{Destination, EditCommand, Intent, Layer, Popup},
    session::Action,
    strings,
    theme::*,
    ui::{self, ActionIcon, Button, Control, MenuItem, Status, Tab, TabIcon, Tone},
    window::Workbench,
};
use gpui::{Context, Div, MouseButton, Role, Stateful, div, prelude::*, px, rgb, rgba};

impl Workbench {
    pub(crate) fn tabs(&self, focused: bool, cx: &mut Context<Self>) -> Div {
        let mut strip = row()
            .id("tabs")
            .role(Role::TabList)
            .gap(px(2.))
            .min_w_0()
            .flex_1()
            .track_scroll(&self.tab_scroll)
            .overflow_x_scroll();
        for tab in &self.view.surfaces.tabs {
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

            let caption = if self
                .view
                .documents
                .get(&id)
                .is_some_and(|d| d.format == "diff")
            {
                "Diff".into()
            } else if !tab.artifact.is_empty() {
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
                    name: format!("{} {}", tab.label, tab.status)
                        .trim_end()
                        .to_owned(),
                    caption,
                    selected,
                    held,
                    icon,
                    status,
                },
            );
            let menu_id = id.clone();
            let label = self
                .bind(label, Intent::Select(id.clone()), cx)
                .reveal(&self.tab_scroll)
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
                .reveal(&self.tab_scroll)
            });
            strip = strip.child(ui::tab_group(format!("tab-{id}"), label, close));
        }
        let failed = self.view.surfaces.tabs.iter().any(|t| t.status == "failed");
        header(focused)
            .gap(px(2.))
            .child(strip)
            .child(self.bind(
                Control::icon(
                    "tabs-menu",
                    "All tabs and actions",
                    ActionIcon::More(failed),
                    None,
                ),
                Intent::TabMenu(self.view.selected_tab().unwrap_or_default().into()),
                cx,
            ))
            .child(self.bind(
                Control::icon("shell", "New shell", ActionIcon::NewShell, Some("Shell")),
                Intent::NewShell,
                cx,
            ))
    }
    pub(crate) fn close_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        self.popup = None;
        if self.view.can_close(id)
            && let Some(tab) = self.view.surfaces.tabs.iter().find(|t| t.id == id)
        {
            if tab.kind == "terminal" && !matches!(tab.status.as_str(), "succeeded" | "failed") {
                self.confirm = Some(id.to_owned());
            } else {
                self.dispatch(Action::Close(id.into()), cx);
            }
        }
        cx.notify();
    }
    fn tab_menu(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let mut menu = column();
        let tabs = &self.view.surfaces.tabs;
        for tab in tabs {
            let target = tab.id.clone();
            menu = menu.child(self.bind_in(
                Layer::Menu,
                Control::menu(
                    target.clone(),
                    tab.label.clone(),
                    MenuItem::Detail(Status(
                        tab.status.clone(),
                        if tab.status == "failed" {
                            Tone::Failure
                        } else {
                            Tone::Quiet
                        },
                    )),
                ),
                Intent::Select(target),
                cx,
            ));
        }
        if self.view.can_close(id)
            && let Some(index) = tabs.iter().position(|t| t.id == id)
        {
            menu = menu.child(
                small()
                    .mt_2()
                    .pt_2()
                    .px_2()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .truncate()
                    .child(tabs[index].label.clone()),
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
            .items_start()
            .px_3()
            .pt(px((self.height * 0.12).min(104.)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.composing() {
                        this.dismiss(cx);
                    }
                }),
            );
        if let Some(model) = self.editor.switcher() {
            return Some(cover.child(self.chooser(model, cx)));
        }
        let id = self.confirm.as_ref()?;
        let tab = self.view.surfaces.tabs.iter().find(|t| &t.id == id)?;
        Some(
            cover.child(
                column()
                    .id("confirm")
                    .role(Role::AlertDialog)
                    .aria_label("Close this terminal?")
                    .occlude()
                    .bg(rgb(HOVER))
                    .border_1()
                    .border_color(rgb(EDGE))
                    .rounded(px(9.))
                    .w(px(360.))
                    .max_w_full()
                    .p(px(18.))
                    .gap(px(10.))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Close this terminal?"),
                    )
                    .child(
                        div()
                            .text_color(rgb(DIM))
                            .child(format!("Closing {} stops its running process.", tab.label)),
                    )
                    .child(
                        row()
                            .justify_end()
                            .child(self.bind_in(
                                Layer::Confirm,
                                Control::button("stop", "Stop and close", Button::Destructive),
                                Intent::Stop(id.clone()),
                                cx,
                            ))
                            .child(self.bind_in(
                                Layer::Confirm,
                                Control::button("keep", "Keep open", Button::Primary),
                                Intent::Keep,
                                cx,
                            )),
                    ),
            ),
        )
    }
    pub(crate) fn popover(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let popup = self.popup.as_ref()?;
        let mut panel = column()
            .id("popover")
            .track_scroll(&self.menu_scroll)
            .role(Role::Menu)
            .occlude()
            .absolute()
            .shadow_xl()
            .border_1()
            .border_color(rgb(EDGE))
            .rounded(px(8.))
            .p(px(6.))
            .max_h(px(self.height * 0.65))
            .overflow_y_scroll()
            .bg(rgb(HOVER));
        panel = match popup {
            Popup::Docs => panel
                .left(px((self.rail_width() + self.agent_width() - 306.).max(8.)))
                .w(px(294.))
                .when(self.stacked(), |d| d.bottom(px(self.agent_height() + 6.)))
                .when(!self.stacked(), |d| d.top(px(80.)))
                .child(self.documents(Layer::Menu, cx)),
            Popup::Tabs(id) => panel
                .right(px(16.))
                .top(px(80.))
                .w(px(268.))
                .child(self.tab_menu(id, cx)),
            Popup::App => panel
                .top(px(40.))
                .right(px(8.))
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
                    small()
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
