use super::*;
use crate::{
    link::Secret,
    machines::{self as swap, Attempt, Order, Press, Step},
    ui::Tip as _,
};
use gpui::Role;
use strings::machines::*;

impl Settings {
    pub(super) fn sync_machines(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        self.machines = owner.read(cx).swapping.news.clone();
        self.attempt = self.machines.attempt.clone();
        let asked = match &self.attempt {
            Some(Attempt {
                step: Step::Asked(question),
                ..
            }) => Some(question),
            _ => None,
        };
        // Another page may be showing, which would not take the answer away.
        Prompt::expire(&mut self.prompt, asked, cx);
        cx.notify();
    }

    /// Closing Settings ends what only it shows.
    pub(super) fn stop_picking(&mut self, cx: &mut App) {
        if let Some(prompt) = self.prompt.take() {
            prompt.take(cx);
        }
        let owner = self.owner.clone();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |main, cx| main.settings_closed(cx));
        });
    }

    pub(super) fn connect(&mut self, machine: Machine, cx: &mut Context<Self>) {
        self.with_main(cx, |main, window, cx| {
            main.change_machine(machine, true, window, cx)
        });
    }

    /// Goes on with the swap. The edits stay in case it fails.
    pub(super) fn agree_to_lose(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.discard = false;
        self.forgone = Some((id, self.edits(cx)));
        if let Some(origin) = self.origin.take() {
            origin.focus(window, cx);
        }
        self.with_main(cx, move |main, window, cx| main.swap(id, window, cx));
        cx.notify();
    }

    /// Ends the swap that the question here was for, if it was for one.
    pub(super) fn end_asking(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.swap.take() {
            self.with_main(cx, move |main, _, cx| main.end_swap(id, cx));
        }
    }

    /// Takes away the question that a swap was waiting on when it ended.
    pub(crate) fn drop_question(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.swap.take_if(|swap| *swap == id).is_some() {
            self.discard = false;
            self.after = None;
            if let Some(origin) = self.origin.take() {
                origin.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// The main window asks this one about unsaved edits, so this must be done here.
    pub(super) fn with_main(
        &self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let (owner, main) = (self.owner.clone(), self.main);
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                owner.update(cx, |main, cx| act(main, window, cx))
            });
        });
    }

    /// The typed host, unless there is no use in connecting to it.
    fn other(&self, cx: &App) -> Option<Machine> {
        let host = self.another.read(cx).text().trim();
        let busy = self.attempt.as_ref().is_some_and(|a| a.step.busy());
        (!host.is_empty() && !busy && self.rpc.machine.host() != Some(host))
            .then(|| Machine::away(host))
    }

    fn connect_other(&mut self, cx: &mut Context<Self>) {
        if let Some(machine) = self.other(cx) {
            self.another
                .update(cx, |field, cx| field.set(String::new(), cx));
            self.connect(machine, cx);
        }
    }

    pub(super) fn enter_machine(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Machines {
            return false;
        }
        if self.another.read(cx).focus.is_focused(window) {
            self.connect_other(cx);
        } else if self.prompt.as_ref().is_some_and(|p| p.typing(window, cx)) {
            self.press(Press::Answer, cx);
        } else {
            return false;
        }
        true
    }

    fn press(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Cancel | Press::Close => {
                if let Some(id) = self.attempt.as_ref().map(|attempt| attempt.swap.id) {
                    self.with_main(cx, move |main, _, cx| main.end_swap(id, cx));
                }
            }
            Press::Again => {
                if let Some(attempt) = self.attempt.clone() {
                    self.connect(attempt.swap.machine, cx);
                }
            }
            Press::Answer | Press::Trust => {
                let Some(prompt) = &self.prompt else { return };
                let typed: Secret = prompt.take(cx);
                let answer = if press == Press::Trust {
                    swap::yes()
                } else {
                    typed
                };
                self.desk.order(Order::Answer(prompt.id(), answer));
            }
        }
        cx.notify();
    }

    pub(super) fn whose_settings(&self) -> Option<Div> {
        let host = self.rpc.machine.host().filter(|_| !self.alone())?;
        Some(
            row()
                .debug_selector(|| "whose-settings".to_owned())
                .flex_none()
                .items_start()
                .gap(units(10.))
                .px(units(11.))
                .pt(units(9.))
                .pb(units(6.))
                .text_color(rgb(DIM))
                .child(icon(Icon::Machine, DIM))
                .child(div().min_w_0().child(settings_of(host))),
        )
    }

    pub(super) fn machines(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let news = self.machines.clone();
        let attempt = self.attempt.clone();
        let asked = match &attempt {
            Some(Attempt {
                step: Step::Asked(question),
                ..
            }) => Some(question),
            _ => None,
        };
        Prompt::sync(&mut self.prompt, asked, !self.discard, window, cx);
        // A question has its own first stop.
        let answers = attempt.as_ref().filter(|_| asked.is_none());
        let busy = answers.map(|attempt| attempt.step.busy());
        if self.was_busy != busy && busy.is_some() && self.focus.is_focused(window) {
            self.next.focus(window, cx);
        }
        self.was_busy = busy;

        let mut rows = vec![Machine::default()];
        rows.extend(news.hosts.iter().map(|host| Machine::away(host)));
        for more in [
            attempt.as_ref().map(|attempt| &attempt.swap.machine),
            Some(&self.rpc.machine),
        ]
        .into_iter()
        .flatten()
        {
            if !rows.contains(more) {
                rows.insert(1, more.clone());
            }
        }
        let busy = busy == Some(true);
        let mut list = column().flex_none().mb(units(28.));
        let mut raised = false;
        for (index, machine) in rows.iter().enumerate() {
            let own = attempt.as_ref().filter(|a| &a.swap.machine == machine);
            let open = own.is_some_and(|a| !a.step.busy());
            let line = self.machine_line(index, machine, own, busy, cx);
            raised = open;
            list = list.child(match own.filter(|_| open) {
                Some(attempt) => ui_block(self.scale)
                    .child(line)
                    .child(div().pl(units(30.)).child(self.machine_panel(attempt, cx))),
                None => line,
            });
        }
        let (hint, command) = another_hint();
        // GPUI sets a font only on a whole run, which a highlight makes of the command.
        let hint = gpui::StyledText::new(hint)
            .with_highlights([(command.clone(), rgb(DIM).into())])
            .with_font_family_overrides(vec![(command, mono_font().family)]);
        let connect = Control::button("connect-another", CONNECT, Button::Neutral);
        let connect = if self.other(cx).is_some() {
            connect.on_activate(cx.listener(|this, _, _, cx| this.connect_other(cx)))
        } else {
            connect.disabled()
        };
        let another = divider(self.flow())
            .when(!self.stacked, |d| d.items_start())
            .when(raised, |d| d.border_color(gpui::transparent_black()))
            .min_h(units(54.))
            .py(units(11.))
            .child(
                column()
                    .when(!self.stacked, |d| d.flex_1())
                    .child(swap::told("another", ANOTHER))
                    .child(small().child(hint)),
            )
            .child(
                row()
                    .gap(units(9.))
                    .when(!self.stacked, |d| d.flex_none().w(units(300.)))
                    .child(mono(div()).flex_1().min_w_0().child(self.another.clone()))
                    .child(connect.reveal(self.scroll())),
            );
        column()
            .flex_none()
            .child(
                Metrics(13., 19.)
                    .apply(div())
                    .max_w(units(460.))
                    .mb(units(14.))
                    .text_color(rgb(DIM))
                    .child(swap::told("machines-intro", INTRO)),
            )
            .children(news.trouble.map(warning))
            .child(list.child(another))
    }

    fn machine_line(
        &self,
        index: usize,
        machine: &Machine,
        own: Option<&Attempt>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let host = machine.host();
        let name = host.unwrap_or(HERE).to_owned();
        let now = machine == &self.rpc.machine;
        let mut line = row()
            .flex_none()
            .min_h(units(54.))
            .py(units(11.))
            .gap(units(14.))
            .child(icon(
                if host.is_some() {
                    Icon::Machine
                } else {
                    Icon::Computer
                },
                DIM,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(BRIGHT))
                    .child(swap::told(("machine-name", index), name)),
            );
        if now {
            line = line.child(
                swap::told("this-window", THIS_WINDOW)
                    .flex_none()
                    .text_color(rgb(DIM)),
            );
        }
        if own.is_some_and(|attempt| attempt.step.busy()) {
            let cancel = Control::button("cancel-connect", strings::CANCEL, Button::Neutral)
                .track(&self.next)
                .on_activate(cx.listener(|this, _, _, cx| this.press(Press::Cancel, cx)));
            return line.child(swap::busy()).child(cancel.reveal(self.scroll()));
        }
        if now || own.is_some() {
            return line;
        }
        let connect = Control::button(("connect", index), CONNECT, Button::Neutral)
            .named(connect_to(host.unwrap_or("this computer")));
        let to = machine.clone();
        line = line.child(
            if busy {
                connect.disabled()
            } else {
                connect.on_activate(cx.listener(move |this, _, _, cx| this.connect(to.clone(), cx)))
            }
            .reveal(self.scroll()),
        );
        let Some(host) = host.map(str::to_owned) else {
            return line;
        };
        let label = forget(&host);
        let tip = label.clone();
        line.child(
            icon_button(("forget", index), label, Icon::Close)
                .content(|d| d.tip(tip))
                .on_activate(cx.listener(move |this, _, _, _| {
                    this.desk.list(Some(host.clone()));
                }))
                .reveal(self.scroll()),
        )
    }

    fn machine_panel(&self, attempt: &Attempt, cx: &mut Context<Self>) -> Div {
        let host = attempt.swap.machine.host();
        let scroll = self.scroll().clone();
        let copy = self.copy("copy-possess", POSSESS.into(), cx);
        let bind = |control: Control, press: Press| {
            let control = if press == Press::Again {
                control.track(&self.next)
            } else {
                control
            };
            control
                .on_activate(cx.listener(move |this, _, _, cx| this.press(press, cx)))
                .reveal(&scroll)
        };
        match &attempt.step {
            Step::Asked(question) => match &self.prompt {
                Some(prompt) => swap::question(host.unwrap_or_default(), question, prompt, bind),
                None => div(),
            },
            Step::Failed(down) => swap::failure(host, down, || copy, bind),
            Step::Opened => {
                let text = opened(host);
                div().child(
                    div()
                        .id("machine-opened")
                        .role(Role::Status)
                        .aria_label(text.clone())
                        .child(text),
                )
            }
            _ => div(),
        }
    }
}

/// The raised block that holds the row in use.
fn ui_block(scale: f32) -> Div {
    column()
        .flex_none()
        .mt(units(4.))
        .mb(units(13.))
        .mx(units(-14.))
        .px(units(14.))
        .pb(units(16.))
        .rounded(units(RADIUS))
        .bg(rgb(RAISED))
        .shadow(vec![
            gpui::BoxShadow::new(px(0.), px(6. * scale), gpui::black().opacity(0.5)),
            gpui::BoxShadow::new(px(0.), px(5. * scale), rgb(BLUE).into()),
        ])
}

#[cfg(test)]
impl Settings {
    /// An edit that cannot be saved, since anything else would save itself.
    pub(crate) fn edit_for_test(&mut self, cx: &mut Context<Self>) {
        self.clean_for_test(cx);
        let editor = &self.form.as_ref().unwrap().editor;
        editor.update(cx, |field, cx| field.set("no file".into(), cx));
    }
    pub(crate) fn clean_for_test(&mut self, cx: &mut Context<Self>) {
        self.loading = false;
        self.form = Some(Form::new(Default::default(), cx));
        cx.notify();
    }
    pub(crate) fn can_leave_for_test(&mut self, cx: &mut Context<Self>) -> bool {
        self.allow_close(cx)
    }
    pub(crate) fn edit_more_for_test(&mut self, cx: &mut Context<Self>) {
        let owner = self.owner_for_test();
        owner.update(cx, |field, cx| field.set("more".into(), cx));
    }
    pub(crate) fn leave_for_test(&mut self, cx: &mut Context<Self>) {
        self.page(Page::General, cx);
    }
    pub(crate) fn dirty_for_test(&self, cx: &App) -> bool {
        self.unsaved(cx)
    }
    pub(crate) fn owner_for_test(&self) -> Entity<Input> {
        self.form.as_ref().unwrap().new_owner.clone()
    }
    pub(crate) fn another_for_test(&self) -> &Entity<Input> {
        &self.another
    }
    pub(crate) fn pages_for_test(&self) -> Vec<&'static str> {
        self.pages()
            .iter()
            .map(|&page| PAGE_NAMES[page as usize])
            .collect()
    }
}
