use super::*;

impl Dialog {
    pub(super) fn working(&self, window: &mut Window, cx: &gpui::App) -> Div {
        let adding = self.picker.is_some();
        let mut panel = column()
            .p(units(32.))
            .gap(units(8.))
            .child(secondary().child(if adding {
                strings::ADDING_REPOSITORIES
            } else {
                strings::CREATING_SESSION
            }))
            .child(
                tight(heading(Metrics(21., 27.)))
                    .truncate()
                    .child(if adding {
                        self.session_name.clone()
                    } else {
                        self.name.read(cx).text().to_owned()
                    }),
            )
            .child(mono(small()).truncate().child(self.preview.clone()));
        if self.window_close.is_some() {
            panel = panel.child(strings::WAIT_WINDOW);
        }
        let mut list = column()
            .id("creation-progress")
            .flex_1()
            .overflow_y_scroll()
            .gap(units(6.));
        let input = &self.repos.input;
        let picks = input.repos.iter().map(|p| (&p.id, p.role == "editing"));
        let upgrades = input.upgrades.iter().map(|id| (id, true));
        for (id, editing) in picks.chain(upgrades) {
            let event = self.progress.0.get(id);
            let (status, percent) = match event {
                Some(p) if p.status == "failed" => (p.error.clone(), 0),
                Some(p) if p.status == "completed" && p.step == "worktree" => {
                    (strings::READY.to_owned(), 100)
                }
                Some(p) if p.status == "advanced" => (
                    format!("{} {}%", p.phase, p.percent),
                    p.percent.clamp(0, 100),
                ),
                Some(p) if p.step == "mirror" && p.status != "completed" => {
                    (strings::CLONING.into(), 0)
                }
                Some(_) => (strings::CHECKING_OUT.into(), 0),
                None => (strings::WAITING.into(), 0),
            };
            let step = format!("progress-{id}");
            let done = ui::glide(step, percent as f32 / 100., 0.250, window, cx);
            let (org, name) = id.split_once('/').unwrap_or(("", id));
            let detail = if editing {
                org.to_owned()
            } else {
                strings::read_only_owner(org)
            };
            list = list.child(
                column()
                    .flex_none()
                    .bg(rgb(RAISED))
                    .child(
                        row()
                            .px(units(12.))
                            .h(units(43.))
                            .child(div().min_w_0().truncate().child(name.to_owned()))
                            .child(small().min_w_0().flex_1().truncate().child(detail))
                            .child(small().child(status)),
                    )
                    .child(
                        div()
                            .h(units(5.))
                            .child(div().h_full().bg(rgb(BLUE)).w(gpui::relative(done))),
                    ),
            );
        }
        panel = panel.child(list);
        if let Some(abort) = self.abort.clone() {
            // Dropping this Confirm stream cancels only this add. Abort targets the whole session.
            panel = panel.child(
                row().child(
                    Control::button("abort-add", strings::STOP_ADDING, Button::Neutral)
                        .on_activate(move |_, _, _| abort.abort()),
                ),
            );
        }
        panel
    }
}
