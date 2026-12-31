use crate::{
    commands::{Copied, Intent, Layer, Popup},
    session::View,
    strings,
    theme::*,
    ui::{self, Action, Button, Control, KeySize},
    window::Workbench,
};
use gpui::{Context, Div, FontWeight, Role, Stateful, div, prelude::*, rgb};
use qrouton_rpc::v1;

impl View {
    /// The release that is out for this computer. A daemon elsewhere speaks of its own
    /// host, where nothing pressed here could install it.
    pub(crate) fn release(&self) -> Option<&v1::Release> {
        self.machine.here()?;
        self.update.release.as_ref()
    }

    /// What installs the release that is out. The daemon names one only on macOS.
    pub(crate) fn update_command(&self) -> Option<&str> {
        let release = self.release()?;
        (!release.command.is_empty()).then_some(release.command.as_str())
    }
}

impl Workbench {
    /// The one key above New session. A build that waits for a restart comes before a
    /// release, even a newer one.
    pub(crate) fn upgrade_key(&self, wide: bool, cx: &mut Context<Self>) -> Option<Div> {
        let release =
            |cx: &mut _| Some(column().pb(units(8.)).child(self.update_control(wide, cx)?));
        self.restart_key(wide, cx).or_else(|| release(cx))
    }

    fn update_control(&self, wide: bool, cx: &mut Context<Self>) -> Option<Action> {
        let release = self.view.release()?;
        let opens_page = self.view.update_command().is_none();
        let key = Control::update(strings::update_to(&release.version), opens_page, wide);
        Some(if opens_page {
            self.bind(key, Intent::ReleasePage, cx)
        } else {
            let key = key
                .latched(matches!(self.popup, Some(Popup::Update)))
                .menu_key(&self.update_key);
            self.bind(key, Intent::Update, cx)
        })
    }

    pub(crate) fn update_panel(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let command = self.view.update_command()?;
        let version = &self.view.release()?.version;
        let copied = matches!(self.copied, Some((Copied::Update, _)));
        let copy = Control::feedback("copy-update", strings::COPY, strings::COPIED, copied)
            .size(KeySize::Small);
        let page = Control::button("release-page", strings::OPEN_RELEASE_PAGE, Button::Neutral);
        let body = column()
            .flex_none()
            .items_start()
            .text_color(rgb(ON_KEY))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(BRIGHT))
                    .child(strings::release_out(version)),
            )
            .child(
                div()
                    .mt(units(3.))
                    .child(strings::update_command(&self.view.update.running)),
            )
            .child(
                row()
                    .w_full()
                    .mt(units(11.))
                    .gap(units(PAD))
                    .py(units(4.))
                    .pl(units(11.))
                    .pr(units(5.))
                    .rounded(units(2.))
                    .bg(rgb(WELL))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(units(2.))
                            .bg(rgb(WELL_SHADE)),
                    )
                    .child(
                        CAPTION
                            .apply(mono(div()))
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(STANDARD.label))
                            .child(command.to_owned()),
                    )
                    .child(self.bind_in(Layer::Menu, copy, Intent::CopyUpdate, cx)),
            )
            .child(div().mt(units(15.)).child(strings::UPDATE_DOWNLOADED))
            .child(div().mt(units(9.)).child(self.bind_in(
                Layer::Menu,
                page,
                Intent::ReleasePage,
                cx,
            )));
        let scroll = self.menu_scroll.clone();
        let owner = cx.weak_entity();
        Some(
            ui::menu_cover("dismiss-update", move |window, cx| {
                let _ = owner.update(cx, |this, cx| this.close_popup(window, cx));
            })
            .child(ui::menu_panel(
                "update-panel",
                ui::Placement::Above(self.update_key.clone()),
                330.,
                move |panel| {
                    panel
                        .role(Role::Dialog)
                        .aria_label(strings::UPDATE)
                        .p(units(16.))
                        .pb(units(18.))
                        .track_scroll(&scroll)
                        .overflow_y_scroll()
                        .child(body)
                },
            )),
        )
    }
}
