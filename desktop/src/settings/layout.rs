use super::*;
use gpui::{ElementId, FontWeight};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    General,
    Agents,
    Connections,
    Folders,
    Machines,
    Stickers,
}
pub(super) const PAGES: [Page; 6] = [
    Page::General,
    Page::Agents,
    Page::Connections,
    Page::Folders,
    Page::Machines,
    Page::Stickers,
];
impl Page {
    fn label(self) -> &'static str {
        PAGE_NAMES[self as usize]
    }
    fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Settings,
            Self::Agents => Icon::Play,
            Self::Connections => Icon::Link,
            Self::Folders => Icon::Folder,
            Self::Machines => Icon::Machine,
            Self::Stickers => Icon::Star,
        }
    }
}
pub(super) fn group(label: &'static str) -> Div {
    column()
        .flex_none()
        .child(tight(heading(Metrics(16., 22.))).mb(units(4.)).child(label))
}
pub(super) fn section() -> Div {
    column().flex_none().gap(units(28.))
}
pub(super) fn detail() -> Div {
    column()
        .flex_none()
        .bg(rgb(SHELL))
        .px(units(16.))
        .py(units(14.))
        .rounded(units(RADIUS))
        .gap(units(8.))
}
pub(super) fn divider(d: Div) -> Div {
    d.border_t_1().border_color(rgb(LINE))
}
pub(super) fn warning(text: impl Into<gpui::SharedString>) -> Div {
    small().text_color(rgb(GOLD)).child(text.into())
}
pub(super) fn code(text: impl Into<gpui::SharedString>) -> Div {
    mono(LABEL.apply(div()))
        .text_color(rgb(DIM))
        .min_w_0()
        .child(text.into())
}
pub(super) fn remove(id: impl Into<ElementId>, label: &str) -> Control {
    icon_button(id, format!("{} {label}", strings::REMOVE), Icon::Close)
}
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    label: impl Into<gpui::SharedString>,
    symbol: Icon,
) -> Control {
    Control::feature(id, label).content(|d| d.px_0().size(units(26.)).child(icon(symbol, QUIET)))
}
impl Form {
    pub(super) fn invalid(&self, cx: &App) -> bool {
        self.editor_invalid(cx)
            || self.commands.value(cx).is_err()
            || self.sticker_invalid(cx)
            || self.shared.iter().any(|r| r.invalid(cx))
    }
}
impl Settings {
    pub(super) fn flow(&self) -> Div {
        if self.stacked {
            column().gap(units(8.)).flex_none()
        } else {
            row().min_w_0().gap(units(14.)).flex_none()
        }
    }
    pub(super) fn setting(&self, name: &str, hint: &str) -> Div {
        ui::setting(name, hint).when(self.stacked, |d| {
            d.flex_col().items_stretch().gap(units(8.))
        })
    }
    pub(super) fn scroll(&self) -> &gpui::ScrollHandle {
        &self.scroll[self.page as usize]
    }
    pub(super) fn copy(
        &self,
        id: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) -> ui::Action {
        Control::feedback(
            id,
            strings::COPY,
            strings::COPIED,
            self.copied.is_some_and(|(key, _)| key == id),
        )
        .on_activate(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            let token = (id, std::time::Instant::now());
            this.copied = Some(token);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ui::FEEDBACK_DURATION).await;
                let _ = this.update(cx, |this, cx| {
                    if this.copied == Some(token) {
                        this.copied = None;
                        cx.notify()
                    }
                });
            })
            .detach()
        }))
        .reveal(self.scroll())
    }
    pub(super) fn snippet(&self, id: &'static str, value: &str, cx: &mut Context<Self>) -> Div {
        row()
            .min_w_0()
            .flex_wrap()
            .child(
                code(value.to_owned())
                    .text_color(rgb(TEXT))
                    .flex_1()
                    .min_w(units(120.))
                    .bg(rgb(WELL))
                    .rounded(units(2.))
                    .px(units(11.))
                    .py(units(7.)),
            )
            .child(self.copy(id, value.to_owned(), cx))
    }
    fn warning(&self, page: Page, cx: &App) -> bool {
        let Some(f) = &self.form else { return false };
        match page {
            Page::General => f.editor_invalid(cx),
            Page::Agents => {
                self.profile_error.is_some()
                    || self
                        .statuses
                        .as_ref()
                        .is_some_and(|ss| ss.iter().any(|s| s.state == "signed-out"))
                    || f.commands.value(cx).is_err()
                    || self
                        .profiles
                        .as_ref()
                        .is_some_and(|v| v.runners.iter().any(|r| !r.warning.is_empty()))
            }
            Page::Connections => {
                self.github_error.is_some()
                    || self.github.as_ref().is_some_and(|s| s.check != "valid")
                    || self.linear_result.as_ref().is_some_and(Result::is_err)
                    || self.here() && f.base.linear.as_ref().is_some_and(|l| !l.error.is_empty())
            }
            Page::Folders => {
                f.shared.iter().any(|r| r.missing(cx) || r.invalid(cx))
                    || self.search_error.is_some()
                    || self
                        .search
                        .as_ref()
                        .is_some_and(|s| !matches!(s.state.as_str(), "ready" | "pulling"))
            }
            Page::Machines => false,
            Page::Stickers => f.sticker_invalid(cx),
        }
    }
    pub(super) fn pages(&self) -> &'static [Page] {
        if self.alone() {
            &[Page::Machines]
        } else {
            &PAGES
        }
    }
    fn navigation(&self, cx: &mut Context<Self>) -> Div {
        let mut nav = column().gap(units(2.)).flex_none();
        for &page in self.pages() {
            let active = self.page == page;
            let warn = self.warning(page, cx);
            let name = page.label();
            let key = Control::feature(("settings", page as usize), name)
                .quiet_when(active)
                .selected(active)
                .content(|d| {
                    d.justify_start()
                        .w_full()
                        .h(units(34.))
                        .gap(units(if self.stacked { 6. } else { 10. }))
                        .px(units(if self.stacked { 7. } else { 11. }))
                        .when(active, |d| {
                            d.bg(rgb(SESSION_SELECTED))
                                .mb(units(6.))
                                .shadow(vec![gpui::BoxShadow::new(
                                    px(0.),
                                    px(5. * self.scale),
                                    rgb(BLUE).into(),
                                )])
                                .font_weight(FontWeight::MEDIUM)
                        })
                        .child(icon(page.icon(), DIM))
                        .child(div().min_w_0().flex_1().truncate().child(name))
                        .when(warn, |d| {
                            d.aria_description(ATTENTION)
                                .child(icon(Icon::Warning, GOLD))
                        })
                });
            nav = nav.child(key.on_activate(cx.listener(move |this, _, _, cx| this.page(page, cx))))
        }
        nav
    }
    fn config_key(&self, compact: bool, cx: &mut Context<Self>) -> Option<ui::Action> {
        if !self.here() {
            return None;
        }
        let key = Control::feature("open-config", strings::OPEN_CONFIG).content(|d| {
            d.justify_start()
                .px(units(10.))
                .h(units(34.))
                .gap(units(10.))
                .text_color(rgb(DIM))
                .child(icon(Icon::Doc, DIM))
                .when(!compact, |d| d.child(strings::OPEN_CONFIG))
        });
        Some(if self.writable() {
            key.on_activate(cx.listener(|this, _, _, cx| this.open_config(cx)))
        } else {
            key.disabled()
        })
    }
    fn body(&self, pad: f32, body: Div) -> impl IntoElement + use<> {
        column()
            .flex_1()
            .id(("settings-page", self.page as usize))
            .overflow_y_scroll()
            .track_scroll(self.scroll())
            .px(units(pad))
            .pt(units(10.))
            .pb(units(18.))
            .child(body)
    }
    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let dirty = self.dirty(cx);
        let mut bar = column()
            .flex_none()
            .gap(units(9.))
            .px(units(16.))
            .pb(units(14.));
        let status = self.status();
        if !status.is_empty()
            && status != strings::SAVED
            && (self.recovery.pending.is_none() || !self.rpc.active())
        {
            bar = bar.child(
                column()
                    .id("settings-error")
                    .max_h(units(76.))
                    .overflow_y_scroll()
                    .child(warning(status)),
            )
        }
        if self.restart && self.writable() {
            bar = bar.child(
                self.setting(
                    strings::RESTART_FOLDERS,
                    if self.drafting {
                        strings::RESTART_ENDS_DRAFT
                    } else {
                        strings::RESTART_HINT
                    },
                )
                .child(row().child({
                    let key = Control::button("restart", RESTART, Button::Neutral);
                    if self.drafting {
                        key.disabled()
                    } else {
                        key.on_activate(cx.listener(|this, _, _, cx| this.restart(cx)))
                    }
                })),
            )
        }
        if !self.accounts.saving
            && !self.installing
            && self.recovery.pending.is_none()
            && self.rpc.active()
            && dirty
        {
            let save = Control::button("settings-save", strings::SAVE_CHANGES, Button::Primary);
            bar = bar.child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .gap(units(10.))
                    .child(
                        Control::button(
                            "settings-reload",
                            strings::DISCARD_RELOAD,
                            Button::Neutral,
                        )
                        .on_activate(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
                    .child(
                        if self.writable() && self.form.as_ref().is_some_and(|f| !f.invalid(cx)) {
                            save.on_activate(cx.listener(|this, _, _, cx| this.save(cx)))
                        } else {
                            save.disabled()
                        },
                    ),
            )
        }
        bar
    }
}
impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        set_scale(window, self.scale);
        self.menu_focus.clear();
        self.restore_account_focus(window, cx);
        let width = f32::from(window.viewport_size().width) / self.scale;
        let compact = width < 640.;
        let rail = if compact {
            0.
        } else if width < 760. {
            196.
        } else {
            220.
        };
        self.stacked = width - rail < 655.;
        let pad = if self.stacked { 16. } else { 34. };
        let nav = column()
            .flex_none()
            .h_full()
            .w(units(rail))
            .px(units(10.))
            .pb(units(12.))
            .child(frame::header(
                row()
                    .h(units(48.))
                    .px(units(9.))
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(!cfg!(target_os = "macos"), |d| d.child(strings::SETTINGS)),
            ))
            .child(
                column()
                    .flex_1()
                    .id("settings-nav")
                    .overflow_y_scroll()
                    .child(self.navigation(cx)),
            )
            .children(self.config_key(false, cx))
            .children(self.whose_settings());
        let dirty = self.dirty(cx);
        let mut header = row()
            .flex_none()
            .h(units(if compact { 54. } else { 74. }))
            .pl(units(pad))
            .pr(units(14.))
            .pt(units(if compact { 0. } else { 10. }));
        let picker = ui::MenuKey::default();
        if compact {
            header = header
                .child(
                    Control::select("settings-picker", self.page.label().into())
                        .named(PAGE_PICKER.into())
                        .content(|d| d.flex_shrink(1.).min_w_0())
                        .latched(self.picker)
                        .menu_key(&picker)
                        .on_activate(cx.listener(|this, _, w, cx| {
                            this.open_menu(w, cx);
                            this.picker = true;
                            cx.notify()
                        })),
                )
                .child(div().flex_1())
                .children(self.config_key(true, cx));
        } else {
            header = header.child(tight(title()).flex_1().child(self.page.label()))
        }
        if self.message == strings::SAVED && !dirty && width >= 400. {
            header = header.child(code(strings::SAVED))
        }
        if !dirty
            && !self.accounts.saving
            && !self.installing
            && self.recovery.pending.is_none()
            && self.rpc.active()
        {
            header = header.child(
                icon_button("settings-reload", RELOAD, Icon::Refresh)
                    .on_activate(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
        }
        if !cfg!(target_os = "macos") {
            header = header.child(
                icon_button("close-settings", CLOSE_SETTINGS, Icon::Close)
                    .on_activate(cx.listener(|this, _, w, cx| this.close(w, cx))),
            )
        }
        let mut content = ui::raised_panel()
            .flex_1()
            .h_full()
            .when(compact && cfg!(target_os = "macos"), |d| d.pt(units(34.)))
            .child(frame::header(header));
        if compact && self.picker {
            let mut list = column();
            for &page in self.pages() {
                let key = Control::menu_icon(
                    ("settings", page as usize),
                    page.label(),
                    page.icon(),
                    ui::MenuItem::Action,
                    None,
                    true,
                )
                .selected(self.page == page)
                .menu_focus(&self.menu_focus);
                list = list.child(
                    key.on_activate(cx.listener(move |this, _, w, cx| {
                        this.dismiss_menu(w, cx);
                        this.page(page, cx);
                    }))
                    .reveal(&self.menu_scroll),
                );
            }
            content = content.child(self.choices(picker, 210., list, cx));
        }
        if self.page == Page::Machines {
            let body = self.machines(window, cx);
            content = content.child(self.body(pad, body));
        } else if self.recovery.pending.is_none() || !self.rpc.active() {
            if let Some(f) = &self.form {
                let body = match self.page {
                    Page::General => self.general(f, cx),
                    Page::Agents => self.agents(f, cx),
                    Page::Connections => self.connections(f, cx),
                    Page::Folders => self.folders(f, cx),
                    Page::Machines => unreachable!("drawn without a form"),
                    Page::Stickers => self.stickers(f, cx),
                };
                content = content.child(self.body(pad, body));
            } else {
                content = content.child(div().flex_1())
            }
        } else {
            content = content.child(div().flex_1().p(units(pad)).child(
                if self.recovery.pending == Some(Pending::Load) {
                    LOADING
                } else {
                    SAVING
                },
            ))
        }
        if dirty || self.restart || (!self.status().is_empty() && self.status() != strings::SAVED) {
            content = content.child(self.footer(cx))
        }
        if self.discard {
            if self.origin.is_none() {
                self.origin = Some(window.focused(cx).unwrap_or_else(|| self.focus.clone()));
                self.keep.focus(window, cx);
            }
            content = column()
                .size_full()
                .items_center()
                .justify_center()
                .child(ui::confirmation(
                    ui::Prompt {
                        title: strings::DISCARD_SETTINGS.into(),
                        detail: strings::DISCARD_DETAIL,
                        id: "discard-settings",
                        action: strings::DISCARD,
                        safe: strings::KEEP_EDITING,
                    },
                    None,
                    |action| {
                        action.on_activate(cx.listener(|this, event, w, cx| {
                            if ui::safe_enter(event) {
                                this.keep_editing(w, cx);
                            } else if let Some(id) = this.swap.take() {
                                this.agree_to_lose(id, w, cx);
                            } else {
                                w.remove_window();
                            }
                        }))
                    },
                    |action| {
                        action
                            .track(&self.keep)
                            .on_activate(cx.listener(|this, _, w, cx| this.keep_editing(w, cx)))
                    },
                    self.scale,
                ));
        }
        interface(row())
            .gap_0()
            .size_full()
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .id("settings-window")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &platform::CloseWindow, w, cx| this.close(w, cx)))
            .on_action(cx.listener(|this, _: &platform::ZoomIn, _, cx| this.zoom(Zoom::In, cx)))
            .on_action(cx.listener(|this, _: &platform::ZoomOut, _, cx| this.zoom(Zoom::Out, cx)))
            .on_action(
                cx.listener(|this, _: &platform::ActualSize, _, cx| this.zoom(Zoom::Reset, cx)),
            )
            .on_action(|_: &platform::FullScreen, w, _| w.toggle_fullscreen())
            .on_action(|_: &platform::Minimize, w, _| w.minimize_window())
            .on_action(|_: &platform::Maximize, w, _| w.zoom_window())
            .when(!self.discard && !compact, |d| d.child(nav.h_full()))
            .child(
                column()
                    .flex_1()
                    .h_full()
                    .pr(units(8.))
                    .pl(units(if compact { 8. } else { 0. }))
                    .pt(units(8.))
                    .pb(units(15. - PANEL_DEPTH))
                    .child(content),
            )
            .children(frame::Frame::read(window, cx).edges())
    }
}
