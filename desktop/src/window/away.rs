use super::*;

const NOTICE: std::time::Duration = std::time::Duration::from_secs(6);

impl Workbench {
    /// Names the machine a remote window shows, and opens the way to another. Compact
    /// leaves only its icon.
    pub(crate) fn host_menu(&self, compact: bool, cx: &mut Context<Self>) -> Option<ui::Action> {
        let host = self.view.machine.host()?.to_owned();
        let control = Control::host("machine", host, compact)
            .latched(matches!(self.popup, Some(Popup::Host)))
            .menu_key(&self.host_key);
        Some(self.bind(control, Intent::HostMenu, cx))
    }

    /// Says that another window is opening, where nothing else does.
    pub(super) fn swap_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let attempt = self.swapping.unseen().filter(|_| !self.lost_card())?;
        if !attempt.step.busy() {
            return None;
        }
        Some(
            row()
                .flex_none()
                .px_3()
                .py_1()
                .gap(units(MAIN_GAP))
                .child(crate::machines::busy())
                .child(self.bind(
                    Control::button("stop-swap", strings::CANCEL, Button::Neutral),
                    Intent::StopSwap,
                    cx,
                )),
        )
    }

    /// Copies the command that brings a port on the host here. Opening the link
    /// would show whatever this computer has at that port.
    pub(crate) fn copy_forward(&mut self, port: u16, cx: &mut Context<Self>) {
        let Some(command) = self.view.machine.forward(port) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
        let fade = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE).await;
            let _ = this.update(cx, |this, cx| {
                this.forward = None;
                cx.notify();
            });
        });
        self.forward = Some((command, fade));
        cx.notify();
    }

    pub(super) fn forward_notice(&self) -> Option<Div> {
        let (command, _) = self.forward.as_ref()?;
        let heading = strings::link_there(self.view.machine.host()?);
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(units(18.))
                .px(units(18.))
                .child(
                    column()
                        .id("link-elsewhere")
                        .debug_selector(|| "link-elsewhere".to_owned())
                        .role(gpui::Role::Status)
                        .aria_label(format!("{heading}. {} {command}", strings::LINK_COPIED))
                        .w_full()
                        .max_w(units(460.))
                        .px(units(16.))
                        .pt(units(13.))
                        .pb(units(15.))
                        .rounded(units(RADIUS))
                        .bg(rgb(MENU))
                        .border_b(units(5.))
                        .border_color(rgb(MENU_HOVER))
                        .shadow_md()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(BRIGHT))
                                .child(heading),
                        )
                        .child(
                            div()
                                .mb(units(10.))
                                .text_color(rgb(ON_KEY))
                                .child(strings::LINK_COPIED),
                        )
                        .child(
                            LABEL
                                .apply(mono(div()))
                                .px(units(13.))
                                .pt(units(10.))
                                .pb(units(11.))
                                .rounded(units(BADGE_RADIUS))
                                .bg(rgb(WELL))
                                .child(command.clone()),
                        ),
                ),
        )
    }
}
