use super::*;
use crate::{
    link::{Down, Order, Question, Reason, Status},
    machines::{self, Press, Prompt, Step},
};
use gpui::{KeyDownEvent, Role};

/// How long a drop lasts before the card says anything of it.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Lost {
    /// Whether the window has ever had its daemon.
    pub(super) reached: bool,
    /// Runs from the drop until the window has its daemon again.
    wait: Option<gpui::Task<()>>,
    card: bool,
    prompt: Option<Prompt>,
}

impl Workbench {
    /// Whether this window has shown its host, and now cannot reach it.
    pub(crate) fn lost(&self) -> bool {
        self.view.machine.host().is_some()
            && self.lost.reached
            && !matches!(self.view.status, State::Connected)
    }

    /// Whether the card is in the way. A talk goes on without it.
    pub(crate) fn lost_card(&self) -> bool {
        self.lost.card && !self.presenting()
    }

    pub(super) fn watch_loss(&mut self, cx: &mut Context<Self>) {
        if !self.lost() {
            Prompt::expire(&mut self.lost.prompt, None, cx);
            self.lost.wait = None;
            self.swapping.found();
            if std::mem::take(&mut self.lost.card) {
                // The card's keys go with it, and the terminal has the keyboard again.
                self.navigating = false;
                let shown = self.swapping.unseen();
                if let Some(attempt) = shown.filter(|a| matches!(a.step, Step::Failed(_))) {
                    self.end_swap(attempt.swap.id, cx);
                }
            }
            return;
        }
        self.switching = None;
        // The window may not be drawn to take the question away with its answer.
        Prompt::expire(
            &mut self.lost.prompt,
            self.view.link.as_ref().and_then(|n| n.question.as_ref()),
            cx,
        );
        if self.lost.wait.is_some() {
            return;
        }
        self.lost.wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                this.lost.card = true;
                this.dismiss(cx);
            });
        }));
    }

    fn asked(&self) -> Option<&Question> {
        self.view.link.as_ref()?.question.as_ref()
    }

    pub(super) fn sync_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut prompt = self.lost.prompt.take();
        let asked = self.asked().filter(|_| self.lost_card());
        let top = self.layer() == Layer::Lost;
        Prompt::sync(&mut prompt, asked, top, window, cx);
        self.lost.prompt = prompt;
    }

    /// Leaves typing to the prompt, and has Enter send it.
    pub(crate) fn lost_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let prompt = self.lost.prompt.as_ref();
        if self.layer() != Layer::Lost || !prompt.is_some_and(|p| p.typing(window, cx)) {
            return false;
        }
        match e.keystroke.key.as_str() {
            "enter" => self.press_lost(Press::Answer, cx),
            "escape" => self.press_lost(Press::Cancel, cx),
            // The window's own keys for these still work.
            "tab" | "f6" => return false,
            _ => {
                return !crate::shortcuts::shortcut(&e.keystroke, false, cfg!(target_os = "macos"))
                    .is_some_and(|key| self.command_allowed(key));
            }
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(crate) fn press_lost(&mut self, press: Press, cx: &mut Context<Self>) {
        let order = match press {
            Press::Again => Order::Try { ask: true },
            Press::Cancel | Press::Close => Order::Cancel,
            Press::Answer | Press::Trust => {
                let Some(prompt) = &self.lost.prompt else {
                    return;
                };
                let typed = prompt.take(cx);
                let answer = if press == Press::Trust {
                    machines::yes()
                } else {
                    typed
                };
                Order::Answer(prompt.id(), answer)
            }
        };
        // The question goes with the next news, so nothing can be sent twice.
        let _ = self.commands.link.send(order);
        cx.notify();
    }

    fn bind_lost<'a>(
        &'a self,
        cx: &'a Context<Self>,
    ) -> impl FnMut(Control, Press) -> ui::Action + 'a {
        move |control, press| self.bind_in(Layer::Lost, control, Intent::Lost(press), cx)
    }

    pub(super) fn lost_overlay(&self, cx: &mut Context<Self>) -> Option<Div> {
        use strings::machines::*;
        let host = self
            .view
            .machine
            .host()
            .filter(|_| self.lost_card())?
            .to_owned();
        let news = self.view.link.clone();
        let mut card = column()
            .id("lost-card")
            .debug_selector(|| "lost-card".to_owned())
            .role(Role::AlertDialog)
            .aria_label(out_of_reach(&host))
            .occlude()
            .flex_none()
            .w(units(460.))
            .max_w_full()
            .px(units(24.))
            .pt(units(20.))
            .pb(units(22.))
            .rounded(units(RADIUS))
            .bg(rgb(RAISED))
            .shadow(vec![
                gpui::BoxShadow::new(
                    px(0.),
                    px(20. * self.view.scale()),
                    gpui::black().opacity(0.45),
                )
                .blur_radius(px(50. * self.view.scale())),
                gpui::BoxShadow::new(
                    px(0.),
                    px(7. * self.view.scale()),
                    gpui::black().opacity(0.5),
                ),
                gpui::BoxShadow::new(px(0.), px(6. * self.view.scale()), rgb(CARD_EDGE).into()),
            ])
            .text_color(rgb(ON_KEY));
        let title = |text: String| {
            heading(DIALOG_TITLE)
                .mb(units(6.))
                .text_color(rgb(BRIGHT))
                .child(machines::told("lost-title", text))
        };
        if let Some((question, prompt)) = self.asked().zip(self.lost.prompt.as_ref()) {
            card = card.child(title(NEEDS_ANSWER.into())).child(
                machines::question(&host, question, prompt, self.bind_lost(cx)).mt(units(12.)),
            );
            return Some(self.over_everything(card, cx));
        }
        let mut again = TRY_NOW;
        match news.map(|news| news.status) {
            Some(Status::Connecting) => {
                let cancel = self.bind_lost(cx)(
                    Control::button("cancel-try", strings::CANCEL, Button::Neutral),
                    Press::Cancel,
                );
                card = card.child(title(connecting_to(&host))).child(
                    row()
                        .justify_between()
                        .mt(units(6.))
                        .child(machines::busy())
                        .child(cancel),
                );
                return Some(self.over_everything(card, cx));
            }
            Some(Status::Down(down)) if !down.again => {
                again = strings::TRY_AGAIN;
                card = card.child(title(machines::headline(Some(&host), &down)));
                if down.reason == Reason::Refused {
                    card = card.child(machines::told("stopped", STOPPED).mb(units(11.)));
                }
                card = card.child(self.lost_words("card-words", &host, &down, cx));
            }
            status => {
                let down = match status {
                    Some(Status::Down(down)) => down,
                    // The link is up, so what failed was the way from there to the daemon.
                    _ => Down {
                        reason: Reason::Lost,
                        ..Default::default()
                    },
                };
                let line = if down.reason == Reason::Lost {
                    format!("{TRYING} {}", agents_work(&host))
                } else if down.own {
                    format!("{TRYING} {}", down.text)
                } else {
                    TRYING.into()
                };
                card = card.child(title(lost(&host))).child(
                    row()
                        .id("lost-state")
                        .role(Role::Status)
                        .aria_label(line.clone())
                        .items_start()
                        .gap(units(8.))
                        .child(div().mt(units(5.)).child(ui::working("trying")))
                        .child(div().min_w_0().flex_1().child(line)),
                );
                if !down.own && !down.text.is_empty() {
                    let words = down.text.trim_end().to_owned();
                    card = card.child(machines::well(words, Some("card-words")).mt(units(11.)));
                }
            }
        }
        let mut keys = row()
            .flex_wrap()
            .justify_end()
            .gap(units(9.))
            .mt(units(18.));
        match self.swapping.unseen() {
            Some(attempt) if attempt.step.busy() || attempt.step == Step::Opened => {
                keys = keys.child(machines::busy()).child(self.bind_in(
                    Layer::Lost,
                    Control::button("stop-swap", strings::CANCEL, Button::Neutral),
                    Intent::StopSwap,
                    cx,
                ));
                return Some(self.over_everything(card.child(keys), cx));
            }
            Some(attempt) => {
                if let Step::Failed(down) = &attempt.step {
                    let place = attempt.swap.machine.host();
                    card = card
                        .child(
                            div()
                                .mt(units(14.))
                                .mb(units(9.))
                                .text_color(rgb(DANGER_ON_KEY))
                                .child(machines::told(
                                    "swap-failure",
                                    machines::headline(place, down),
                                )),
                        )
                        .child(self.lost_words("swap-words", place.unwrap_or_default(), down, cx));
                }
            }
            None => (),
        }
        let key = |id, label, strength, intent| {
            let control = Control::button(id, label, strength);
            self.bind_in(Layer::Lost, control, intent, cx)
        };
        let keys = keys
            .child(key(
                "card-machines",
                MENU,
                Button::Neutral,
                Intent::Machines,
            ))
            .child(key("card-here", USE_HERE, Button::Neutral, Intent::UseHere))
            .child(key(
                "try-now",
                again,
                Button::Lifted,
                Intent::Lost(Press::Again),
            ));
        Some(self.over_everything(card.child(keys), cx))
    }

    fn lost_words(
        &self,
        name: &'static str,
        host: &str,
        down: &Down,
        cx: &mut Context<Self>,
    ) -> Div {
        let host = Some(host).filter(|host| !host.is_empty());
        machines::said(host, down, Some(name), || {
            let copied = matches!(&self.copied, Some((Copied::Possess, _)));
            self.bind_in(
                Layer::Lost,
                Control::feedback("copy-possess", strings::COPY, strings::COPIED, copied),
                Intent::CopyPossess,
                cx,
            )
        })
    }

    /// Covers the window, except for the keys that close and move it.
    fn over_everything(&self, card: gpui::Stateful<Div>, cx: &mut Context<Self>) -> Div {
        let frame = crate::frame::header(
            row()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(units(HEADER))
                .px_3()
                .children(self.frame_buttons(Layer::Lost, true, cx))
                .child(div().flex_1())
                .children(self.frame_buttons(Layer::Lost, false, cx)),
        )
        // The keys under the card have the same names, and would share each other's state.
        .id("lost-frame");
        ui::scrim()
            .items_center()
            .px_3()
            .child(frame)
            .child(interface(div()).max_w_full().child(card))
    }
}
