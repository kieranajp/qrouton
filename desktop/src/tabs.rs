use crate::{
    commands::{Address, Destination, EditCommand, Intent, Layer, Popup, Shortcut},
    machines::Leave,
    session::{Action, View},
    strings,
    theme::*,
    ui::{self, ActionIcon, Control, MenuItem, Tab, TabIcon},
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
        leave: Leave,
    },
}

pub(crate) struct Confirmation {
    pub action: Decision,
    pub keep: gpui::FocusHandle,
    /// Holds every control in the dialog.
    pub frame: gpui::FocusHandle,
    pub origin: Option<gpui::FocusHandle>,
    selection: u64,
}

impl Decision {
    /// The swap that waits for this answer.
    pub fn swap(&self) -> Option<u64> {
        match self {
            Self::Discard {
                leave: Leave::Swap(id),
            } => Some(*id),
            _ => None,
        }
    }
}

impl Confirmation {
    /// Whether the question stands when the window behind it shows something else.
    pub fn moves(&self) -> bool {
        matches!(&self.action, Decision::Session(req) if req.clean.tried)
    }

    /// Tells one question from the next in the same dialog.
    pub fn version(&self) -> u64 {
        match &self.action {
            Decision::Session(req) => req.clean.version,
            _ => 0,
        }
    }

    fn lifetime<'a>(view: &'a View, id: &str) -> Option<&'a str> {
        view.panes
            .iter()
            .find(|pane| pane.target.id == id)
            .map(|pane| pane.target.lifetime.as_str())
    }

    pub fn valid(&self, workbench: &Workbench, cx: &gpui::App) -> bool {
        let view = &workbench.view;
        if let Decision::Session(req) = &self.action
            && req.stays()
        {
            return true;
        }
        (self.selection == view.selection || self.moves())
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
                            cx,
                        )
                }
                Decision::Discard { .. } => true,
            }
    }
}

impl Workbench {
    pub(crate) fn confirm_action(&mut self, action: Decision, cx: &mut Context<Self>) {
        if !matches!(self.popup, Some(Popup::More)) {
            self.popup = None;
        }
        self.confirm = Some(Confirmation {
            keep: cx.focus_handle().tab_stop(true),
            frame: cx.focus_handle(),
            origin: None,
            selection: self.view.selection,
            action,
        });
        cx.notify();
    }
}

pub(crate) struct TabName {
    pub icon: TabIcon,
    caption: String,
    pub full: String,
}

pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(char::is_control, "")
}

fn tab_icon(tab: &qrouton_rpc::v1::Tab) -> Option<TabIcon> {
    if tab.status == "waiting" {
        return Some(TabIcon::Waiting);
    }
    Some(match tab.kind.as_str() {
        "overview" => TabIcon::Tree,
        "terminal" => match tab.status.as_str() {
            _ if tab.stopped => TabIcon::Stopped,
            "succeeded" => TabIcon::Done,
            "failed" => TabIcon::Failed(tab.exit_code),
            _ if tab.icon == "shell" => TabIcon::Shell,
            _ => TabIcon::Running,
        },
        "assets" | "gallery" => TabIcon::Gallery,
        _ if tab.format == "assets" => TabIcon::Gallery,
        _ if tab.format == "diff" => TabIcon::Changes,
        _ if tab.deck => TabIcon::Slides,
        _ => return None,
    })
}

pub(crate) fn tab_name(view: &View, tab: &qrouton_rpc::v1::Tab) -> TabName {
    let doc = view.documents.get(&tab.id);
    let meta = view
        .chrome
        .documents
        .iter()
        .chain(
            view.chrome
                .repository_documents
                .iter()
                .flat_map(|repo| &repo.documents),
        )
        .find(|entry| {
            !entry.path.is_empty()
                && (entry.path == tab.source
                    || doc.is_some_and(|doc| entry.path == doc.source || entry.path == doc.path))
        });
    let badge = if tab.badge.is_empty() {
        meta.map_or("", |entry| &entry.id)
    } else {
        &tab.badge
    };
    let kind = meta
        .map(|entry| entry.kind.as_str())
        .or_else(|| doc.and_then(|doc| doc.kind.as_deref()))
        .unwrap_or(&tab.artifact);
    let icon = tab_icon(tab).unwrap_or_else(|| {
        if doc.is_some_and(|d| d.format == "diff") {
            TabIcon::Changes
        } else if doc.is_some_and(|d| d.deck) {
            TabIcon::Slides
        } else {
            TabIcon::document(kind, badge)
        }
    });
    let caption = if !tab.command_name.is_empty() {
        one_line(&tab.command_name)
    } else if let Some(meta) = meta {
        listed_title(view, meta)
    } else {
        document_caption(&one_line(&tab.label), badge)
    };
    let full = if badge.is_empty() || caption.eq_ignore_ascii_case(badge) {
        caption.clone()
    } else {
        format!("{badge} {caption}")
    };
    TabName {
        caption: if caption == badge {
            String::new()
        } else {
            caption
        },
        icon,
        full,
    }
}

/// The first heading of a loaded document, when its listing has no title to use instead.
pub(crate) fn loaded_heading(
    view: &View,
    doc: &qrouton_rpc::v1::SessionDocument,
) -> Option<String> {
    if !doc.title.is_empty() || doc.path.is_empty() {
        return None;
    }
    let loaded = view
        .documents
        .values()
        .find(|d| d.source == doc.path || d.path == doc.path)?;
    let mut lines = loaded
        .text
        .lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty())
        .peekable();
    if lines.peek() == Some(&"---") {
        lines.next();
        lines.by_ref().find(|line| *line == "---");
    }
    let title = lines.find(|line| !line.is_empty())?.strip_prefix("# ")?;
    Some(one_line(title))
}

pub(crate) fn document_title(
    doc: &qrouton_rpc::v1::SessionDocument,
    heading: Option<&str>,
) -> String {
    if !doc.title.is_empty() {
        one_line(&doc.title)
    } else if let Some(heading) = heading {
        heading.to_owned()
    } else {
        document_caption(&one_line(&doc.name), &doc.id)
    }
}

pub(crate) fn listed_title(view: &View, doc: &qrouton_rpc::v1::SessionDocument) -> String {
    document_title(doc, loaded_heading(view, doc).as_deref())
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

pub(crate) struct Preview(pub String);

impl Render for Preview {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        menu_caption()
            .font_family(interface_font().family)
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
    compact_more: bool,
    scroll: bool,
    viewport: f32,
    pinned_width: f32,
    shell_width: f32,
    selection: String,
    selected_slot: Option<usize>,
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

    pub(crate) fn hidden(&self, view: &View) -> usize {
        view.surfaces.tabs.len().saturating_sub(self.visible.len())
    }
    pub(crate) fn is_hidden(&self, view: &View, id: &str) -> bool {
        view.surfaces
            .tabs
            .iter()
            .position(|t| t.id == id)
            .is_some_and(|i| !self.visible.contains(&i))
    }
    pub fn layout(view: &View, compared: Option<&str>, width: f32, window: &gpui::Window) -> Self {
        let tabs = &view.surfaces.tabs;
        let selection = view.selected_tab().unwrap_or_default();
        let mut visible: Vec<_> = tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.pinned
                    || t.id == selection
                    || matches!(tab_icon(t), Some(TabIcon::Failed(_) | TabIcon::Waiting))
            })
            .map(|(i, _)| i)
            .collect();
        let shell_label = width >= 500.;
        let compact_more = width < 460.;
        let compact_overview = width < 410.;
        let pinned_width = if compact_overview { 34. } else { 105. };
        let shell_width = if shell_label { 80. } else { KEY_SMALL };
        let measure = |index: usize| {
            let tab = &tabs[index];
            if tab.pinned {
                return pinned_width;
            }
            let name = tab_name(view, tab);
            let len = name.caption.len();
            let mut font = interface_font();
            font.weight = gpui::FontWeight::MEDIUM;
            let text = window.text_system().layout_line(
                name.caption,
                pixels(window, BODY.0),
                &[gpui::TextRun {
                    len,
                    font,
                    color: rgb(TEXT).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            let mark = if matches!(name.icon, TabIcon::Badge(_)) {
                28.
            } else {
                14.
            };
            let split = if compared == Some(tab.id.as_str()) {
                ICON_SIZE + GAP
            } else {
                0.
            };
            (f32::from(text.width) / view.scale()).min(TAB_CAPTION_MAX)
                + split
                + mark
                + TAB_PAD
                + KEY_GAP
                + TAB_CLOSE
                + 2. * TAB_CLOSE_GAP
        };
        let controls = |count: usize| {
            let hidden = tabs.len() - count;
            let more = if hidden == 0 {
                0.
            } else {
                ui::tab_menu_width(hidden, compact_more) + TAB_CONTROL_GAP
            };
            more + shell_width + PAD + TAB_CONTROL_GAP
        };
        let mut used = visible.iter().map(|&i| measure(i)).sum::<f32>()
            + visible.len().saturating_sub(1) as f32 * TAB_GAP;
        for index in 0..tabs.len() {
            if visible.len() >= 5 {
                break;
            }
            if visible.contains(&index) {
                continue;
            }
            let next = used + measure(index) + TAB_GAP;
            if next + controls(visible.len() + 1) > width {
                continue;
            }
            used = next;
            visible.push(index);
        }
        visible.sort_unstable_by_key(|&i| (!tabs[i].pinned, i));
        let scroll = used + controls(visible.len()) > width;
        let reserved =
            visible.iter().filter(|&&i| tabs[i].pinned).count() as f32 * (pinned_width + TAB_GAP);
        let viewport = (width - reserved - controls(visible.len())).max(0.);
        let selected_slot = visible
            .iter()
            .filter(|&&i| !tabs[i].pinned)
            .position(|&i| tabs[i].id == selection);
        Self {
            selected_slot,
            visible,
            compact_overview,
            compact_more,
            shell_label,
            scroll,
            selection: selection.into(),
            viewport,
            pinned_width,
            shell_width,
        }
    }
}

impl Workbench {
    pub(crate) fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut list = row()
            .id("tabs")
            .debug_selector(|| "tabs".to_owned())
            .role(Role::TabList)
            .gap(units(TAB_GAP))
            .h(units(TAB_HEIGHT))
            .min_w_0()
            .flex_1()
            .overflow_hidden();
        let mut strip = row()
            .id("scrolling-tabs")
            .debug_selector(|| "scrolling-tabs".into())
            .gap(units(TAB_GAP))
            .h_full()
            .min_w_0()
            .flex_1()
            .track_scroll(&self.strip_scroll)
            .overflow_x_scroll();
        let tabs = &self.view.surfaces.tabs;
        for &index in &self.strip.visible {
            let tab = &tabs[index];
            let id = tab.id.clone();
            let selected = self.view.selected_tab() == Some(&id);
            let held = self.comparison() == Some(&id);
            let name = tab_name(&self.view, tab);
            let state = name.icon.state();
            let caption = if tab.pinned && self.strip.compact_overview {
                String::new()
            } else {
                name.caption
            };
            let label = Control::tab(
                id.clone(),
                Tab {
                    name: state
                        .map_or_else(|| name.full.clone(), |s| format!("{} · {s}", name.full)),
                    caption,
                    selected,
                    terminal: tab.kind == "terminal",
                    held,
                    icon: name.icon,
                },
            );
            let label = if tab.pinned {
                label.content(|el| el.w_full())
            } else {
                label
            };
            let movable = !tab.pinned && self.command_allowed(Shortcut::TabMenu, cx);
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
            let label = self.bind(label, Intent::Select(id.clone()), cx);
            let idle = label.idle_tab();
            let label = if tab.pinned {
                label
            } else {
                label.reveal(&self.strip_scroll)
            };
            let close = self.view.can_close(&id).then(|| {
                let close = Control::icon(
                    format!("close-{id}"),
                    "Close tab",
                    ActionIcon::CloseTab { selected },
                    None,
                );
                let close = if selected {
                    close
                } else {
                    close.named(format!("Close {}", name.full))
                };
                self.bind(close, Intent::Close(id.clone()), cx)
                    .reveal(&self.strip_scroll)
            });
            let target = id.clone();
            let group = ui::tab_group(format!("tab-{id}"), label, close)
                .when(tab.pinned, |el| {
                    el.flex_none().w(units(self.strip.pinned_width))
                })
                .when(!tab.pinned, |el| {
                    el.max_w(units(self.strip.viewport))
                        .overflow_hidden()
                        .when(self.strip.scroll, |el| el.flex_none())
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                        if this.command_allowed(Shortcut::TabMenu, cx) {
                            this.context_menu(e.position, Popup::Tab(target.clone()), w, cx);
                        }
                    }),
                );
            let group = if movable {
                let middle = id.clone();
                let over = id.clone();
                group
                    .on_aux_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            if middle_click(event) && this.command_allowed(Shortcut::TabMenu, cx) {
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
                            && this.command_allowed(Shortcut::TabMenu, cx)
                            && let Some(to) = this.strip.drop_index(&this.view, &drag.source, &id)
                        {
                            this.run(Intent::Move(drag.source.clone(), to), window, cx);
                        }
                    }))
            } else {
                group
            };
            let group = ui::FadingTab::new(group, idle);
            if tab.pinned {
                list = list.child(group);
            } else {
                strip = strip.child(group);
            }
        }
        let hidden = tabs.len() - self.strip.visible.len();
        crate::frame::header(tab_header())
            .gap(units(TAB_CONTROL_GAP))
            .child(list.child(strip))
            .when(hidden > 0, |header| {
                header.child(
                    self.bind(
                        Control::tab_menu(hidden, self.strip.compact_more)
                            .latched(matches!(self.popup, Some(Popup::More)))
                            .menu_key(&self.more_key),
                        Intent::MoreTabs,
                        cx,
                    ),
                )
            })
            .child(
                self.bind(
                    Control::icon(
                        "shell",
                        strings::NEW_SHELL,
                        ActionIcon::NewShell,
                        self.strip.shell_label.then_some("Shell"),
                    )
                    .content(|el| el.w(units(self.strip.shell_width))),
                    Intent::NewShell,
                    cx,
                ),
            )
            .when(!self.separate_frame(), |d| {
                d.children(self.frame_buttons(crate::commands::Layer::Workbench, false, cx))
            })
    }
    pub(crate) fn close_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        if !matches!(self.popup, Some(Popup::More)) {
            self.popup = None;
        }
        if self.view.can_close(id)
            && let Some(tab) = self.view.surfaces.tabs.iter().find(|t| t.id == id)
        {
            // The daemon calls a shell idle while nothing runs in it.
            if tab.kind == "terminal"
                && !matches!(tab.status.as_str(), "succeeded" | "failed" | "idle")
            {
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
                    self.resume_typing();
                }
                self.dispatch(Action::Close(id.into()), cx);
            }
        }
        cx.notify();
    }
    pub(crate) fn layout_strip(&mut self, width: f32, window: &gpui::Window) {
        let strip = Strip::layout(&self.view, self.comparison(), width, window);
        if (self.strip.selection != strip.selection
            || self.strip.selected_slot != strip.selected_slot
            || self.strip.visible != strip.visible
            || self.strip.viewport != strip.viewport
            || self.strip.scroll != strip.scroll)
            && let Some(i) = strip.selected_slot
        {
            self.strip_scroll.scroll_to_item(i);
        }
        self.strip = strip;
    }
    fn hidden_tabs(&self) -> impl Iterator<Item = (&qrouton_rpc::v1::Tab, TabName)> {
        self.view
            .surfaces
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                if self.strip.visible.contains(&i) {
                    return None;
                }
                let name = tab_name(&self.view, t);
                name.full
                    .to_lowercase()
                    .contains(&self.menu_query)
                    .then_some((t, name))
            })
    }

    pub(crate) fn first_match(&self) -> Option<Intent> {
        match self.popup {
            Some(Popup::More) => self
                .hidden_tabs()
                .next()
                .map(|(t, _)| Intent::Select(t.id.clone())),
            Some(Popup::Docs(_)) => self.first_document(),
            _ => None,
        }
    }

    fn more_tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut list = ui::menu_list(&self.menu_scroll, 408.);
        let mut empty = true;
        for (tab, name) in self.hidden_tabs() {
            empty = false;
            let id = tab.id.clone();
            let state = name.icon.state();
            let item = Control::menu_row(format!("menu-{id}"), name.full.clone()).content(|el| {
                el.pr(units(32.))
                    .group_hover("menu-tab", |d| {
                        d.bg(rgb(MENU_HOVER)).text_color(rgb(BRIGHT))
                    })
                    .child(name.icon.render(true))
                    .child(ui::menu_label(name.caption))
                    .when_some(state, |el, state| {
                        el.aria_description(state.clone()).child(
                            div()
                                .flex_none()
                                .text_color(rgb(if matches!(name.icon, TabIcon::Running) {
                                    TEXT
                                } else {
                                    DIM
                                }))
                                .child(state),
                        )
                    })
            });
            let select = self.bind_in(Layer::Menu, item, Intent::Select(id.clone()), cx);
            let close = Control::icon(
                format!("menu-close-{id}"),
                "Close tab",
                ActionIcon::CloseRow,
                None,
            )
            .named(format!("Close {}", name.full))
            .content(|d| {
                d.absolute()
                    // Covering the row would end its hover, which is what shows this key.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .right(units(5.))
                    .top(units(4.))
                    .size(units(22.))
                    .rounded(units(2.))
                    .opacity(0.)
                    .group_hover("menu-tab", |d| d.opacity(1.))
                    .focus(|d| d.opacity(1.))
                    .hover(|d| d.bg(rgb(0x686d86)).text_color(rgb(BRIGHT)))
            });
            let close = self
                .bind_in(Layer::Menu, close, Intent::Close(id.clone()), cx)
                .menu_accessory();
            let session = Address::new(&self.view, Destination::Blocked);
            let target = id.clone();
            let entry = row()
                .id(format!("menu-row-{id}"))
                .group("menu-tab")
                .gap_0()
                .w_full()
                .h(units(MENU_ROW))
                .flex_none()
                .child(select)
                .child(close)
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                        if matches!(this.popup, Some(Popup::More))
                            && this.strip.is_hidden(&this.view, &target)
                        {
                            this.context_menu(e.position, Popup::Tab(target.clone()), w, cx);
                            cx.stop_propagation();
                        }
                    }),
                )
                .on_aux_click(cx.listener(move |this, event: &gpui::ClickEvent, w, cx| {
                    if middle_click(event)
                        && matches!(this.popup, Some(Popup::More))
                        && this.layer() == Layer::Menu
                        && session.current_session(&this.view)
                    {
                        cx.stop_propagation();
                        this.run(Intent::Close(id.clone()), w, cx);
                        if let Some(dialog) = &this.confirm {
                            dialog.keep.focus(w, cx);
                        }
                    }
                }));
            list = list.child(entry);
        }
        column().child(list.when(empty, |d| d.child(ui::empty_menu("No tabs match"))))
    }

    fn tab_actions(&self, id: &str, cx: &Context<Self>) -> Div {
        let mut items = column();
        let index = self
            .view
            .surfaces
            .tabs
            .iter()
            .position(|t| t.id == id)
            .unwrap_or_default() as i32;
        for (label, step) in [("Move left", -1), ("Move right", 1)] {
            items = items.child(self.bind_in(
                Layer::Menu,
                Control::menu(label, label, MenuItem::Action),
                Intent::Move(id.into(), index + step),
                cx,
            ));
        }
        items.child(ui::separator()).child(self.bind_in(
            Layer::Menu,
            Control::menu("close", "Close tab", MenuItem::Action),
            Intent::Close(id.into()),
            cx,
        ))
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
            let session = |slug: &str| {
                let mut sessions = self.view.chrome.sessions.iter();
                sessions.find(|row| row.slug == slug)
            };
            let prompt = match &confirm.action {
                Decision::Session(req) => {
                    let row = session(&req.slug);
                    if row.is_none() && !confirm.moves() {
                        return None;
                    }
                    req.prompt(row.map(|row| row.name.as_str()))
                }
                Decision::Stop { id, .. } => {
                    let tab = self.view.surfaces.tabs.iter().find(|t| &t.id == id)?;
                    ui::Prompt::stop(&tab.label)
                }
                Decision::Discard { leave } => ui::Prompt {
                    title: if self.unsaved_answers() {
                        strings::DISCARD_ANSWERS.into()
                    } else {
                        strings::machines::DISCARD_SESSION.into()
                    },
                    detail: if self.unsaved_answers() {
                        strings::DISCARD_ANSWERS_DETAIL.into()
                    } else {
                        strings::machines::DISCARD_SESSION_DETAIL.into()
                    },
                    id: "discard",
                    action: Some(match leave {
                        Leave::Quit => strings::DISCARD_QUIT,
                        Leave::Close => strings::DISCARD_CLOSE,
                        Leave::Swap(id) if self.swap_restarts(*id) => strings::DISCARD_RESTART,
                        Leave::Swap(_) => strings::DISCARD_SWITCH,
                    }),
                    safe: strings::KEEP_EDITING,
                    destroys: true,
                },
                Decision::Send { target, .. } => ui::Prompt {
                    title: strings::CONFIRM_SEND.into(),
                    detail: if target.generation == 0 {
                        strings::TAKE_AND_SEND_DETAIL.into()
                    } else {
                        strings::SEND_DETAIL.into()
                    },
                    id: "confirm-send",
                    action: Some(strings::SEND),
                    safe: strings::CANCEL,
                    destroys: false,
                },
            };
            let dialog = ui::confirmation(
                prompt,
                match &confirm.action {
                    Decision::Session(req) => self.session_warning(req, cx),
                    _ => None,
                },
                |action| self.bind_in(Layer::Confirm, action, Intent::Confirm, cx),
                |keep| {
                    let keep = keep.track(&confirm.keep);
                    if self.cleaning_up() {
                        keep.resting()
                    } else {
                        self.bind_in(Layer::Confirm, keep, Intent::Keep, cx)
                    }
                },
                self.view.scale(),
            )
            .track_focus(&confirm.frame)
            .on_any_mouse_down(|_, window, _| window.prevent_default());
            return Some(cover.items_center().child(ui::rise(dialog, cx)));
        }
        if self.form_open() {
            return None;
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
    fn gallery_menu(&self, stamp: u64, index: i32, cx: &Context<Self>) -> Div {
        let here = self.view.machine.here().is_some();
        let mut menu = column();
        for (label, op) in crate::gallery::menu(index, here) {
            menu = menu.child(self.bind_in(
                Layer::Menu,
                Control::menu(label, label, MenuItem::Action),
                Intent::Gallery(stamp, op),
                cx,
            ))
        }
        menu
    }
    pub(crate) fn popover(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        use ui::Placement::*;
        if self.confirm.is_some() {
            return None;
        }
        self.menu_focus.clear();
        let popup = self.popup.as_ref()?;
        if let Some(child) = popup.child() {
            child.focus.clear();
        }
        let pointer = Pointer(
            self.menu_point
                .unwrap_or_else(|| gpui::point(gpui::px(8.), gpui::px(50.))),
        );
        let (placement, width, body) = match popup {
            Popup::Session(slug, _) => (pointer, 234., self.session_menu(slug, false, cx)),
            Popup::Identity(_) => (
                Below(self.title_key.clone()),
                316.,
                self.session_menu(&self.view.chrome.slug, true, cx),
            ),
            Popup::Docs(_) => (Below(self.docs_key.clone()), 400., self.document_menu(cx)),
            Popup::More => (Below(self.more_key.clone()), 372., self.more_tabs(cx)),
            Popup::Tab(id) => (pointer, 176., self.tab_actions(id, cx)),
            Popup::Gallery(stamp, index) => (pointer, 160., self.gallery_menu(*stamp, *index, cx)),
            Popup::Header { id, .. } => {
                let split = if self.companion.as_ref() == Some(id) {
                    strings::REMOVE_COMPARISON
                } else {
                    strings::KEEP_BESIDE
                };
                (
                    pointer,
                    244.,
                    column()
                        .child(self.bind_in(
                            Layer::Menu,
                            Control::menu("compare", split, MenuItem::Action),
                            Intent::Compare(id.clone()),
                            cx,
                        ))
                        .child(self.bind_in(
                            Layer::Menu,
                            Control::menu(
                                "copy-document",
                                strings::COPY_DOCUMENT,
                                MenuItem::Action,
                            ),
                            Intent::Copy(id.clone()),
                            cx,
                        )),
                )
            }
            Popup::Image(page, line) => (
                pointer,
                160.,
                column().child(self.bind_in(
                    Layer::Menu,
                    Control::menu("copy-image", "Copy", MenuItem::Action),
                    Intent::CopyImage(page.clone(), *line),
                    cx,
                )),
            ),
            Popup::Link(page, url, path) => {
                let open = path
                    .clone()
                    .map(Intent::Open)
                    .unwrap_or_else(|| Intent::OpenLink(page.clone(), url.clone()));
                (
                    pointer,
                    160.,
                    column()
                        .child(self.bind_in(
                            Layer::Menu,
                            Control::menu("open-link", "Open link", MenuItem::Action),
                            open,
                            cx,
                        ))
                        .child(self.bind_in(
                            Layer::Menu,
                            Control::menu("copy-link", "Copy link", MenuItem::Action),
                            Intent::CopyAddress(page.clone(), url.clone()),
                            cx,
                        )),
                )
            }
            Popup::Update => return self.update_panel(cx),
            Popup::Restart => return self.restart_panel(cx),
            Popup::Info(title, text) => {
                return Some(
                    ui::scrim()
                        .id("about")
                        .items_center()
                        .justify_center()
                        .child(
                            column()
                                .id("about-dialog")
                                .role(Role::Dialog)
                                .aria_label(*title)
                                .p_4()
                                .gap_3()
                                .bg(rgb(PANEL))
                                .rounded(units(DIALOG_RADIUS))
                                .child(tight(heading(DIALOG_TITLE)).child(*title))
                                .child(text.clone())
                                .child(self.bind_in(
                                    Layer::Menu,
                                    Control::button("dismiss-info", "OK", ui::Button::Primary),
                                    Intent::DismissInfo,
                                    cx,
                                )),
                        ),
                );
            }
            Popup::Host => {
                use strings::machines::*;
                let mut items = column();
                for (id, label, glyph, intent) in [
                    ("use-here", USE_HERE, Icon::Computer, Intent::UseHere),
                    ("machines", MENU, Icon::Machine, Intent::Machines),
                ] {
                    let item = Control::menu_icon(id, label, glyph, MenuItem::Action, None, true);
                    items = items.child(self.bind_in(Layer::Menu, item, intent, cx));
                }
                (Below(self.host_key.clone()), 226., items)
            }
            Popup::App => {
                let terminal = self.menu_origin.is_none()
                    && matches!(self.address().destination, Destination::Terminal(_));
                let mut panel = column();
                use crate::session::Zoom;
                if let Some(restart) = self.resolve(Shortcut::Restart, cx) {
                    let label = strings::restart::MENU;
                    let item = Control::menu("restart-menu", label, MenuItem::Action);
                    panel = panel
                        .child(self.bind_in(Layer::Menu, item, restart, cx))
                        .child(ui::separator());
                }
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
                        panel = panel.child(ui::separator());
                    }
                    let control =
                        Control::menu(id, label, MenuItem::Shortcut(cmd.hint(terminal, false)));
                    let item = if let Some(intent) = self.resolve(cmd, cx) {
                        self.bind_in(Layer::Menu, control, intent, cx)
                    } else {
                        control.disabled()
                    };
                    panel = panel.child(item);
                }

                (Below(self.app_key.clone()), 276., panel)
            }
            Popup::Edit(p, at) => {
                let mut items = column();
                for (command, label) in ui::edit_items(
                    matches!(at.destination, Destination::Search(_)),
                    matches!(at.destination, Destination::Document(_)),
                ) {
                    if command == EditCommand::SelectAll {
                        items = items.child(ui::separator());
                    }
                    items = items.child(self.bind_in(
                        Layer::Menu,
                        Control::menu(label, label, MenuItem::Action),
                        Intent::Edit(at.clone(), command),
                        cx,
                    ));
                }
                (Pointer(*p), 160., items)
            }
        };
        let list = matches!(popup, Popup::More | Popup::Docs(_));
        let search = self
            .menu_search
            .as_ref()
            .filter(|_| list)
            .map(|(f, _)| f.clone());
        let scroll = self.menu_scroll.clone();
        let owner = cx.weak_entity();
        Some(
            ui::menu_cover("dismiss-menu", move |window, cx| {
                let _ = owner.update(cx, |this, cx| this.close_popup(window, cx));
            })
            .child(ui::menu_panel("popover", placement, width, move |panel| {
                panel
                    .when(!list, |d| d.track_scroll(&scroll).overflow_y_scroll())
                    .when_some(search, |d, field| {
                        d.child(div().flex_none().h(units(32.)).mb(units(GAP)).child(field))
                    })
                    .child(body.when(!list, |d| d.flex_none()))
            })),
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
