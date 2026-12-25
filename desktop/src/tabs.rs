use crate::{
    commands::{Destination, EditCommand, Intent, Layer, Popup, Shortcut},
    session::{Action, View},
    strings,
    theme::*,
    ui::{self, ActionIcon, Control, KeySize, MenuItem, Status, Tab, TabIcon, Tone},
    window::Workbench,
};
use gpui::{Context, Div, MouseButton, Role, Stateful, div, prelude::*, rgb, rgba};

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
    let caption = if badge.is_empty() {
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
    };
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
        let selected = view.selected_tab();
        let essential = |i: &usize| tabs[*i].pinned || Some(tabs[*i].id.as_str()) == selected;
        let failed = |i: &usize| tabs[*i].status == "failed";
        let priority = (0..tabs.len())
            .filter(|i| essential(i) || failed(i))
            .count()
            .min(5);
        let first = if tabs.iter().any(|t| t.pinned) {
            TAB_MIN
        } else {
            TAB_MIN + KEY_SMALL
        };
        let fits = |count: usize, shell_label: bool| {
            let menu = ui::tab_menu_width(tabs.len().saturating_sub(count));
            let others = count.saturating_sub(1) as f32 * (TAB_MIN + KEY_SMALL + TAB_GAP);
            let shell = if shell_label { 74. } else { KEY_SMALL };
            first + others + menu + shell + PAD + MAIN_GAP * 2. <= width
        };
        let limit = |label| {
            (2..=tabs.len().min(5))
                .rev()
                .find(|&n| fits(n, label))
                .unwrap_or(2)
        };
        let shell_label = width >= 500. && (limit(true) >= priority || limit(true) == limit(false));
        let limit = limit(shell_label);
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
            compact_overview: !fits(tabs.len().min(2), shell_label),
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
            let held = self.workspace.comparison(&self.view) == Some(&id);
            let name = tab_name(&self.view, tab);
            let icon = if !name.badge.is_empty() {
                TabIcon::Badge(name.badge.to_owned())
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
            let status = match tab.status.as_str() {
                "failed" => Some(Status(tab.status.clone(), Tone::Failure)),
                "waiting" => Some(Status(tab.status.clone(), Tone::Warning)),
                _ => None,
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
                    status,
                },
            );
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
            strip = strip.child(ui::tab_group(format!("tab-{id}"), label, close));
        }
        let hidden = tabs.len() - self.strip.visible.len();
        crate::frame::header(tab_header())
            .gap(units(MAIN_GAP))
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
                let tone = if tab.status == "failed" {
                    Tone::Failure
                } else {
                    Tone::Quiet
                };
                menu = menu.child(self.bind_in(
                    Layer::Menu,
                    Control::menu(
                        format!("menu-{}", tab.id),
                        tab_name(&self.view, tab).full,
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
                    .child(tab_name(&self.view, &tabs[index]).full),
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
                    title: "Discard all unsaved answers?".into(),
                    detail: "Includes other sessions’ drafts.",
                    id: "discard",
                    action: if *quit {
                        "Discard and quit"
                    } else {
                        "Discard and close"
                    },
                    safe: "Keep editing",
                },
                Decision::Send { target, .. } => ui::Prompt {
                    title: "Send and press Enter?".into(),
                    detail: if target.generation == 0 {
                        "This takes control of the provider terminal and submits any unfinished input. Clear any terminal draft first."
                    } else {
                        "This submits any unfinished input. Clear any terminal draft first."
                    },
                    id: "confirm-send",
                    action: "Send",
                    safe: "Cancel",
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
    pub(crate) fn popover(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.menu_focus.clear();
        let popup = self.popup.as_ref()?;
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
            Popup::Session(slug) => panel
                .left(units(x.min(self.width - 270.).max(8.)))
                .top(units(y.min((self.height - height - 8.).max(0.))))
                .w(units(262.))
                .child(self.session_menu(slug, cx).flex_none()),
            Popup::Docs => panel
                .left(units(
                    (self.rail_width() + self.agent_width() - 306.).max(8.),
                ))
                .w(units(294.))
                .when(self.stacked(), |d| {
                    let bottom = self.agent_height() + GAP;
                    d.bottom(units(bottom))
                        .max_h(units((self.height - bottom - GAP).max(0.)))
                })
                .when(!self.stacked(), |d| d.top(units(header)))
                .child(self.documents(Layer::Menu, cx).flex_none()),
            Popup::Tabs(id) => panel
                .left(units((x - 220.).min(self.width - 328.).max(8.)))
                .top(units(
                    y.max(header).min((self.height - height - GAP).max(0.)),
                ))
                .w(units(320.))
                .child(self.tab_menu(id, cx).flex_none()),
            Popup::Document { id, .. } => {
                let split = if self.workspace.kept(id) {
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
                    (
                        "settings",
                        if self.view.mode == crate::session::Mode::Normal {
                            "Settings…"
                        } else {
                            "Settings in Wails…"
                        },
                        Shortcut::Settings,
                    ),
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
                    (EditCommand::Copy, "Copy"),
                    (EditCommand::Cut, "Cut"),
                    (EditCommand::Paste, "Paste"),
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
