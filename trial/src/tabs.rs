use crate::{
    commands::{Destination, EditCommand, Popup},
    session::Action,
    strings,
    theme::*,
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
            let held = self.companion.as_ref() == Some(&id) && !self.companion_hidden();
            let (symbol, color) = match (tab.kind.as_str(), tab.status.as_str()) {
                ("overview", _) => (Icon::Tree, TEAL),
                (_, "failed") => (Icon::Failed, RED),
                (_, "waiting") => (Icon::Working, GOLD),
                ("terminal", "succeeded") => (Icon::Done, GREEN),
                ("terminal", _) if tab.icon == "shell" => (Icon::Shell, BLUE),
                ("terminal", "running") => (Icon::Working, TEAL),
                _ => (Icon::Doc, DIM),
            };
            let mut item = row()
                .id(format!("tab-{id}"))
                .flex_none()
                .gap_0()
                .rounded(px(6.))
                .when(selected, |d| d.bg(rgb(LINE)))
                .hover(|d| d.bg(rgb(HOVER)));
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
            let mut label = control(id.clone(), format!("{} {}", tab.label, tab.status))
                .role(Role::Tab)
                .aria_selected(selected)
                .gap(px(4.))
                .px(px(6.));
            if !tab.badge.is_empty() {
                label = label.child(tag(&tab.badge));
            } else {
                label = label.child(icon(symbol, color));
            }
            let menu_id = id.clone();
            item = item.child(
                label
                    .child(div().max_w(px(144.)).truncate().child(caption))
                    .when(held, |d| d.child(icon(Icon::Split, BLUE)))
                    .when(tab.status == "failed", |d| {
                        d.child(small().text_color(rgb(RED)).child("failed"))
                    })
                    .when(tab.status == "waiting", |d| {
                        d.child(small().text_color(rgb(GOLD)).child("waiting"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dismiss(cx);
                        this.reading = None;
                        this.dispatch(Action::Select(id.clone()), cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.popup = Some(Popup::Tabs(menu_id.clone()));
                            cx.notify();
                        }),
                    ),
            );
            if selected && self.view.can_close(&tab.id) {
                let close = tab.id.clone();
                item = item.child(
                    control(format!("close-{close}"), "Close tab")
                        .px(px(2.))
                        .child(icon(Icon::Close, DIM))
                        .on_click(cx.listener(move |this, _, _, cx| this.close_tab(&close, cx))),
                );
            }
            strip = strip.child(item);
        }
        let failed = self.view.surfaces.tabs.iter().any(|t| t.status == "failed");
        header(focused)
            .gap(px(2.))
            .child(strip)
            .child(
                control("tabs-menu", "All tabs and actions")
                    .px(px(4.))
                    .child(icon(Icon::More, if failed { RED } else { DIM }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.popup = Some(Popup::Tabs(
                            this.view.selected_tab().unwrap_or_default().into(),
                        ));
                        cx.notify()
                    })),
            )
            .child(
                control("shell", "New shell")
                    .px(px(4.))
                    .child(icon(Icon::Plus, GOLD))
                    .child("Shell")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dismiss(cx);
                        this.reading = None;
                        this.dispatch(Action::NewShell, cx)
                    })),
            )
    }
    fn close_tab(&mut self, id: &str, cx: &mut Context<Self>) {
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
            menu = menu.child(
                control(target.clone(), tab.label.clone())
                    .justify_start()
                    .child(div().truncate().flex_1().child(tab.label.clone()))
                    .child(
                        small()
                            .when(tab.status == "failed", |d| d.text_color(rgb(RED)))
                            .child(tab.status.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dismiss(cx);
                        this.reading = None;
                        this.dispatch(Action::Select(target.clone()), cx)
                    })),
            );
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
                    let id = id.to_owned();
                    menu = menu.child(button(label).justify_start().on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.popup = None;
                            this.dispatch(Action::Reorder(id.clone(), to as i32), cx)
                        },
                    )));
                }
            }
            let close = id.to_owned();
            menu = menu.child(
                button("Close tab")
                    .justify_start()
                    .text_color(rgb(RED))
                    .on_click(cx.listener(move |this, _, _, cx| this.close_tab(&close, cx))),
            );
        }
        menu
    }
    pub(crate) fn modal(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let cover = div()
            .id("modal")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x10111b75))
            .flex()
            .justify_center()
            .items_start()
            .px_3()
            .pt(px((self.height * 0.12).min(104.)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.dismiss(cx)),
            );
        if self.switcher {
            return Some(cover.child(self.chooser(cx)));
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
                            .child(
                                button("Stop and close")
                                    .bg(rgb(LINE))
                                    .text_color(rgb(RED))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(id) = this.confirm.take()
                                            && this.view.can_close(&id)
                                        {
                                            this.dispatch(Action::Close(id), cx);
                                        }
                                    })),
                            )
                            .child(
                                button("Keep open")
                                    .bg(rgb(BLUE))
                                    .text_color(rgb(TERMINAL))
                                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                            ),
                    ),
            ),
        )
    }
    pub(crate) fn popover(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let popup = self.popup.as_ref()?;
        let mut panel = column()
            .id("popover")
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
                .child(self.documents(cx)),
            Popup::Tabs(id) => panel
                .right(px(16.))
                .top(px(80.))
                .w(px(268.))
                .child(self.tab_menu(id, cx)),
            Popup::App => panel
                .top(px(40.))
                .right(px(8.))
                .w(px(232.))
                .child(
                    button("Settings in Wails")
                        .justify_start()
                        .on_click(cx.listener(|this, _, _, cx| this.fallback(cx))),
                )
                .child(
                    button(strings::QUIT)
                        .justify_start()
                        .on_click(|_, _, cx| cx.quit()),
                )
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
                    if self.can_edit(at, cmd) {
                        menu = menu.child(
                            button(label)
                                .justify_between()
                                .child(small().child(format!("{prefix}{key}")))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.edit(&address, cmd, cx)),
                                ),
                        );
                    } else {
                        menu =
                            menu.child(small().px_2().py_1().child(format!("{label} unavailable")));
                    }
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
