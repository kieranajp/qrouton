use super::*;
use crate::{
    picker::id,
    theme::*,
    ui::{Action, Button, Control, KeySize},
};
use gpui::{Animation, AnimationExt, Div, Role, div, rgb, rgba};

fn bind(
    cx: &mut Context<Dialog>,
    control: Control,
    apply: impl Fn(&mut Dialog, &mut Context<Dialog>) + 'static,
) -> Action {
    control.on_activate(cx.listener(move |this, _, _, cx| {
        if this.busy.is_none() {
            apply(this, cx);
            cx.notify();
        }
    }))
}

fn button(
    cx: &mut Context<Dialog>,
    key: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    apply: impl Fn(&mut Dialog, &mut Context<Dialog>) + 'static,
) -> Action {
    bind(
        cx,
        Control::button(key, label, Button::Neutral).size(KeySize::Small),
        apply,
    )
}

fn title(text: &str) -> Div {
    heading(Metrics(27., 32.)).child(text.to_owned())
}

pub(super) struct Movement {
    before: Vec<String>,
    changed: String,
    generation: u64,
}

impl Dialog {
    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.search.read(cx).focus.is_focused(window);
        let key = event.keystroke.key.as_str();
        match key {
            "tab" => {
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx)
                } else {
                    window.focus_next(cx)
                }
            }
            "escape" if !event.is_held => {
                if self.bases.take().is_some() || self.choose_github {
                    self.choose_github = false;
                } else if search && !self.query.is_empty() {
                    self.clear_query(cx);
                } else {
                    self.close(cx);
                }
            }
            "up" | "down" if search => {
                let len = self.candidates().len();
                let next = if key == "up" {
                    self.highlighted.saturating_sub(1)
                } else {
                    self.highlighted + 1
                };
                self.highlighted = next.min(len.saturating_sub(1));
                self.scroll.scroll_to_item(
                    self.highlighted
                        + if self.query.is_empty() && !self.choose_github {
                            self.repos.input.repos.len()
                        } else {
                            0
                        },
                );
            }
            "enter" if !event.is_held && self.busy.is_none() => {
                if search
                    && (self.choose_github || !self.query.trim().is_empty())
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.platform
                {
                    if let Some(id) = self.candidates().get(self.highlighted) {
                        self.toggle(id.clone(), cx);
                    }
                } else if self.name.read(cx).focus.is_focused(window)
                    && self.ticket.is_empty()
                    && self.suggest_ticket(cx)
                {
                    self.resolve(cx);
                } else if self.name.read(cx).focus.is_focused(window)
                    || search
                    || self.branch.read(cx).focus.is_focused(window)
                    || event.keystroke.modifiers.control
                    || event.keystroke.modifiers.platform
                {
                    self.next(cx);
                } else {
                    return;
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn clear_query(&mut self, cx: &mut Context<Self>) {
        self.search
            .update(cx, |field, cx| field.set(String::new(), cx));
        self.focus = Some(self.search.read(cx).focus.clone());
    }

    fn candidates(&self) -> Vec<String> {
        let mut rows = self.repos.candidates(&self.query);
        if self.choose_github && self.query.trim().is_empty() {
            rows.splice(..0, self.repos.input.repos.iter().map(|p| p.id.clone()));
        }
        rows
    }

    fn toggle(&mut self, id: String, cx: &mut Context<Self>) {
        if self.choose_github {
            self.error.clear();
            self.github = Some(id);
            self.choose_github = false;
            self.focus = Some(self.name.read(cx).focus.clone());
            return;
        }
        self.bases = None;
        self.error.clear();
        if self.query.is_empty() && !cx.reduce_motion() {
            let generation = self.movement.as_ref().map_or(1, |m| m.generation + 1);
            let before = self
                .repos
                .input
                .repos
                .iter()
                .map(|p| p.id.clone())
                .chain(self.repos.candidates(""))
                .collect();
            self.movement = Some(Movement {
                before,
                changed: id.clone(),
                generation,
            });
        }
        self.repos.toggle(id);
    }

    fn bases(&mut self, id: String, cx: &mut Context<Self>) {
        if self.bases.take().is_some_and(|(current, _)| current == id) {
            return;
        }
        self.bases = Some((id.clone(), Vec::new()));
        let target = id.clone();
        self.call(
            move |rpc| async move {
                RepositoryServiceClient::new(rpc.channel)
                    .branches(
                        rpc.identity
                            .request(v1::RepositoryServiceBranchesRequest { id }),
                    )
                    .await?
                    .into_inner()
                    .branches
                    .ok_or_else(|| Status::data_loss("No branches found"))
            },
            move |this, result, _| {
                if !this.bases.as_ref().is_some_and(|(id, _)| *id == target) {
                    return;
                }
                match result {
                    Ok(branches) => {
                        this.error = branches.error;
                        this.bases = Some((target, branches.branches));
                    }
                    Err(error) => {
                        this.error = error.message().into();
                        this.bases = None;
                    }
                }
            },
            cx,
        );
    }

    fn suggest_ticket(&self, cx: &gpui::App) -> bool {
        let name = self.name.read(cx).text().trim();
        (name.contains('-') || name.contains('#') || name.contains("://"))
            && Source::Name.resolve(name, Some("owner/repo")).is_ok()
    }

    fn details(&self, cx: &mut Context<Self>) -> Div {
        let form = column()
            .gap(units(14.))
            .child(title("What are you working on?"))
            .child(
                column()
                    .h(units(50.))
                    .flex_none()
                    .mt(units(10.))
                    .child(self.name.clone()),
            );
        let mut line = row().flex_wrap();
        if !self.ticket.is_empty() {
            line = line.child(
                mono(small())
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(self.ticket.clone()),
            );
            if self.fetching {
                line = line.child("Loading…");
            } else {
                if !self.ticket_error.is_empty() {
                    line = line.child(button(cx, "ticket-retry", "Try again", |d, cx| {
                        d.fetch(d.ticket.clone(), cx)
                    }));
                }
                if self.seed.ticket.is_empty() {
                    line = line.child(button(cx, "ticket-clear", "Remove ticket", |d, cx| {
                        d.github = None;
                        d.ticket.clear();
                        d.ticket_error.clear();
                        d.preview(cx);
                    }));
                }
            }
        } else if self.source == Source::Name {
            if self.suggest_ticket(cx) {
                line = line.child(button(cx, "ticket-load", "Load ticket", Self::resolve));
            } else {
                line = line.child(small().child("Or enter a ticket number from"));
                for (source, label) in [(Source::Linear, "Linear"), (Source::GitHub, "GitHub")] {
                    line = line.child(button(cx, label, label, move |d, cx| {
                        d.source = source;
                        d.choose_github = source == Source::GitHub && d.issue_repo().is_none();
                        d.focus = Some(d.name.read(cx).focus.clone());
                    }));
                }
            }
        } else {
            if self.source == Source::GitHub {
                let name = self.issue_repo().unwrap_or("Choose repository").to_owned();
                line = line.child(button(cx, "choose-github", name, |d, _| {
                    d.choose_github = true
                }));
            } else {
                line = line.child(small().child("Linear ticket, e.g. PAY-212"));
            }
            line = line
                .child(button(cx, "load", "Load", Self::resolve))
                .child(button(cx, "as-name", "Use name", |d, _| {
                    d.source = Source::Name;
                    d.choose_github = false;
                }));
        }
        let mut form = form
            .child(line)
            .when(!self.ticket_error.is_empty(), |el| {
                el.child(
                    small()
                        .text_color(rgb(GOLD))
                        .child(self.ticket_error.clone()),
                )
            })
            .child(
                column()
                    .h(units(90.))
                    .flex_none()
                    .child(self.description.clone()),
            );
        if !self.preview.is_empty() && !self.name.read(cx).text().is_empty() {
            form = form.child(
                row()
                    .child(
                        mono(small())
                            .flex_1()
                            .truncate()
                            .child(self.preview.clone()),
                    )
                    .child(button(
                        cx,
                        "branch-change",
                        if self.editing_branch {
                            "Done"
                        } else {
                            "Change"
                        },
                        |d, _| d.editing_branch = !d.editing_branch,
                    )),
            );
        }
        if self.editing_branch {
            let mut prefixes = row().flex_wrap();
            for (i, prefix) in self.prefixes.iter().enumerate() {
                prefixes = prefixes.child(bind(
                    cx,
                    Control::button(("prefix", i), prefix.clone(), Button::Neutral)
                        .size(KeySize::Small)
                        .selected(self.prefix == i),
                    move |d, cx| {
                        d.prefix = i;
                        d.preview(cx);
                    },
                ));
            }
            form = form.child(prefixes).child(self.branch.clone());
        }
        form
    }

    fn agent(&self, cx: &mut Context<Self>) -> Div {
        let mut agents = row().flex_wrap();
        for (i, r) in self.runners.iter().enumerate() {
            let name = if r.profile_label.is_empty() {
                if r.profile.is_empty() {
                    r.label.clone()
                } else {
                    format!("{}, {}", r.label, r.profile)
                }
            } else {
                format!("{}, {}", r.label, r.profile_label)
            };
            agents = agents.child(bind(
                cx,
                if i == self.runner {
                    Control::button(("runner", i), name, Button::Neutral)
                        .selected(true)
                        .track(&self.agent_focus)
                } else {
                    Control::button(("runner", i), name, Button::Neutral)
                },
                move |d, _| d.runner = i,
            ));
        }
        if self.runners.is_empty() {
            agents = agents.child("No coding agent found. Install one and reopen New session.");
        }
        let mut form = column()
            .gap(units(22.))
            .child(title("Who runs it, and how?"))
            .child(agents);
        if let Some(selected) = self.runners.get(self.runner) {
            let profile = if selected.profile.is_empty() {
                "Default account"
            } else if selected.profile_label.is_empty() {
                selected.profile.as_str()
            } else {
                selected.profile_label.as_str()
            };
            let status = self
                .accounts
                .iter()
                .find(|r| r.runner == selected.id && r.profile == selected.profile);
            let detail = match status {
                Some(s) if s.state == "signed-in" && !s.email.is_empty() => s.email.as_str(),
                Some(s) if s.state == "signed-in" => "Signed in",
                Some(s) if s.state == "signed-out" => "Signed out",
                _ => "Sign-in unknown",
            };
            form = form.child(
                small()
                    .mt(units(-10.))
                    .text_color(rgb(if status.is_some_and(|s| s.state == "signed-out") {
                        GOLD
                    } else {
                        DIM
                    }))
                    .child(format!("{} · {profile} · {detail}", selected.label)),
            );
        }
        for (guided, label, desc) in [
            (
                true,
                "Guided",
                "Research, plan, then implement. You can read the plan first.",
            ),
            (
                false,
                "Open-ended",
                "No set workflow. You can switch to guided at any point.",
            ),
        ] {
            let selected = self.guided == guided;
            form = form.child(
                column()
                    .bg(rgb(if selected { SELECTION } else { HOVER }))
                    .rounded(units(3.))
                    .border_b(units(5.))
                    .border_color(rgb(if selected { BLUE } else { RAIL }))
                    .p(units(12.))
                    .gap(units(9.))
                    .child(
                        row()
                            .child(bind(
                                cx,
                                Control::button(label, label, Button::Neutral).selected(selected),
                                move |d, _| d.guided = guided,
                            ))
                            .child(div().flex_1())
                            .children(
                                if guided {
                                    vec![RESEARCH, PLAN, GREEN]
                                } else {
                                    vec![ON_KEY]
                                }
                                .into_iter()
                                .map(|c| div().size(units(9.)).bg(rgb(c))),
                            ),
                    )
                    .child(div().text_color(rgb(DIM)).child(desc)),
            );
        }
        form
    }

    fn picker(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = column().gap(units(14.)).child(title(self.label()));
        if self.ask_for_summary {
            return panel.child("Copy the request and paste it into your conversation. The current agent writes a summary, then opens the repository picker. You can switch without adding repositories.");
        }
        if self.guiding() {
            panel=panel.child("The new agent starts with the current agent’s summary, then researches and plans before it changes anything. Adding repositories is optional.");
        }
        if !self.preview.is_empty() {
            panel = panel.child(mono(small()).child(self.preview.clone()));
        }
        for r in &self.repos.held {
            let mut held = row().child(div().min_w_0().flex_1().truncate().child(r.id.clone()));
            if r.role == "reference" {
                held = held.child(self.edit(&r.id, self.repos.input.upgrades.contains(&r.id), cx));
            } else {
                held = held.child(small().child("Editing"));
            }
            panel = panel.child(held);
        }
        panel.child(small().child("Choose repositories to add from the list."))
    }

    fn edit(&self, id: &str, editing: bool, cx: &mut Context<Self>) -> Action {
        let target = id.to_owned();
        bind(
            cx,
            Control::button(
                format!("edit-{id}"),
                if editing { "Edit" } else { "Read only" },
                if editing {
                    Button::Accepted
                } else {
                    Button::Neutral
                },
            )
            .size(KeySize::Small),
            move |d, _| d.repos.flip(&target),
        )
    }

    fn picked(&self, pick: &v1::RepoPick, cx: &mut Context<Self>) -> Div {
        let target = pick.id.clone();
        let drop_id = pick.id.clone();
        let base = if pick.base.is_empty() {
            self.repos
                .available
                .iter()
                .find(|r| id(r) == pick.id)
                .map(|r| r.default_branch.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Base")
        } else {
            pick.base.as_str()
        };
        let mut item = column().flex_none().bg(rgb(HOVER)).child(
            row()
                .h(units(36.))
                .px(units(6.))
                .child(div().flex_1().min_w_0().truncate().child(pick.id.clone()))
                .child(button(
                    cx,
                    format!("base-{}", pick.id),
                    base.chars().take(12).collect::<String>(),
                    move |d, cx| d.bases(target.clone(), cx),
                ))
                .child(self.edit(&pick.id, pick.role == "editing", cx))
                .child(button(
                    cx,
                    format!("remove-{}", pick.id),
                    "×",
                    move |d, cx| d.toggle(drop_id.clone(), cx),
                )),
        );
        if let Some((id, choices)) = &self.bases
            && *id == pick.id
        {
            let mut menu = column()
                .id("branches")
                .max_h(units(150.))
                .overflow_y_scroll();
            if choices.is_empty() {
                menu = menu.child(small().child("Looking for branches…"));
            }
            for name in choices {
                let target = id.clone();
                let value = name.clone();
                menu = menu.child(bind(
                    cx,
                    Control::link(
                        format!("branch-{name}"),
                        name.to_owned(),
                        name.to_owned(),
                        None,
                        None,
                    ),
                    move |d, _| {
                        if let Some(pick) = d.repos.input.repos.iter_mut().find(|p| p.id == target)
                        {
                            pick.base = value.clone();
                        }
                        d.bases = None;
                    },
                ));
            }
            item = item.child(menu);
        }
        item
    }

    fn moving(&self, id: &str, i: usize, child: Div, cx: &gpui::App) -> AnyElement {
        if let Some(m) = &self.movement
            && !cx.reduce_motion()
            && self.query.is_empty()
            && let Some(from) = m.before.iter().position(|v| v == id)
            && i != from
        {
            let dy = 36. * (from as f32 - i as f32);
            let ms = if id == m.changed { 280 } else { 200 };
            return child
                .relative()
                .with_animation(
                    format!("pick-{}-{id}", m.generation),
                    Animation::new(Duration::from_millis(ms)),
                    move |el, t| el.top(units(dy * (1. - t).powi(3))),
                )
                .into_any_element();
        }
        child.into_any_element()
    }

    fn shelf(&self, cx: &mut Context<Self>) -> Div {
        let mut content = column()
            .gap(units(10.))
            .p(units(12.))
            .flex_1()
            .child(
                column()
                    .h(units(34.))
                    .flex_none()
                    .child(self.search.clone()),
            )
            .child(
                row()
                    .child(small().flex_1().child(if self.choose_github {
                        "Choose the GitHub issue repository"
                    } else {
                        "Repositories"
                    }))
                    .child(button(cx, "repos-refresh", "Refresh", |d, cx| {
                        d.repos.refresh_error.clear();
                        d.call(
                            |rpc| async move {
                                RepositoryServiceClient::new(rpc.channel)
                                    .refresh(
                                        rpc.identity
                                            .request(v1::RepositoryServiceRefreshRequest {}),
                                    )
                                    .await?;
                                Ok(())
                            },
                            |d, result, _| {
                                if let Err(error) = result {
                                    d.repos.refresh_error = error.message().into()
                                }
                            },
                            cx,
                        );
                    })),
            );
        if !self.repos.refresh_error.is_empty() {
            content = content.child(
                small()
                    .text_color(rgb(GOLD))
                    .child(self.repos.refresh_error.clone()),
            );
        }
        let picks = &self.repos.input.repos;
        let mut list = column()
            .id("repository-list")
            .track_scroll(&self.scroll)
            .flex_1()
            .overflow_y_scroll();
        let mut picked = 0;
        if !picks.is_empty() && !self.choose_github {
            if self.query.is_empty() {
                for (i, pick) in picks.iter().enumerate() {
                    list = list.child(self.moving(&pick.id, i, self.picked(pick, cx), cx));
                }
                picked = picks.len();
                list = list.child(div().flex_none().h(units(5.)).bg(rgb(BLUE)));
            } else {
                content = content.child(button(
                    cx,
                    "picked",
                    format!("{} picked", picks.len()),
                    Self::clear_query,
                ));
            }
        }
        let available = self.candidates();
        if available.is_empty() && picked == 0 {
            list = list.child(small().child(if self.query.is_empty() {
                "No cached repositories. Add an organisation in Settings or refresh."
            } else {
                "No matches"
            }));
        }
        for (i, id) in available.into_iter().enumerate() {
            let target = id.clone();
            let caption = if picks.iter().any(|p| p.id == id) {
                format!("✓  {id}")
            } else {
                format!("+  {id}")
            };
            let link = bind(
                cx,
                Control::link(format!("pick-{id}"), id.clone(), caption, None, None),
                move |d, cx| d.toggle(target.clone(), cx),
            );
            let item = row()
                .flex_none()
                .h(units(36.))
                .when(
                    i == self.highlighted && (self.choose_github || !self.query.is_empty()),
                    |el| el.bg(rgb(SESSION_SELECTED)),
                )
                .child(link.reveal(&self.scroll));
            list = list.child(self.moving(&id, i + picked, item, cx));
        }
        content.child(list)
    }

    fn guiding(&self) -> bool {
        self.ask_for_summary || self.picker.as_ref().is_some_and(|p| !p.request.is_empty())
    }

    fn label(&self) -> &'static str {
        if self.guiding() {
            "Switch to guided"
        } else if self.picker.is_some() {
            "Add repositories"
        } else {
            "New session"
        }
    }

    fn working(&self) -> Div {
        let mut panel = column()
            .gap(units(14.))
            .p(units(40.))
            .child(title(if self.picker.is_some() {
                "Adding repositories"
            } else {
                "Creating session"
            }))
            .child(mono(small()).child(self.slug().to_owned()));
        if self.window_close.is_some() {
            panel = panel.child("The window will close when creation finishes.");
        }
        if let Some(progress) = &self.progress {
            panel = panel
                .child(progress.repo.clone())
                .child(format!(
                    "{} {} {}",
                    progress.step, progress.phase, progress.status
                ))
                .child(
                    div().h(units(5.)).bg(rgb(RAISED)).child(
                        div()
                            .h_full()
                            .bg(rgb(GREEN))
                            .w(gpui::relative(progress.percent.clamp(0, 100) as f32 / 100.)),
                    ),
                );
        }
        if let Some(abort) = self.abort.clone() {
            // Dropping this Confirm stream cancels only this add. Abort targets the whole session.
            panel = panel.child(
                row().child(
                    Control::button("abort-add", "Stop adding", Button::Neutral)
                        .on_activate(move |_, _, _| abort.abort()),
                ),
            );
        }
        panel
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let action = if self.uncertain {
            "Check again"
        } else if self.finished {
            "Close"
        } else if !self.ready {
            if self.seed.generation > 0 {
                "Reconnect draft"
            } else {
                "Try again"
            }
        } else if self.ask_for_summary {
            "Copy request"
        } else if self.picker.is_some() {
            self.label()
        } else if self.agent_step {
            "Create session"
        } else {
            "Choose an agent"
        };
        let mut footer = row()
            .flex_none()
            .flex_wrap()
            .justify_end()
            .px(units(36.))
            .pt(units(12.))
            .pb(units(20.))
            .bg(rgb(RAIL));
        if self.picker.is_none() {
            for step in [false, true] {
                footer = footer.child(
                    div()
                        .w(units(18.))
                        .h(units(11.))
                        .border_b(units(4.))
                        .border_color(rgb(EDGE))
                        .bg(rgb(if !step || self.agent_step { BLUE } else { EDGE })),
                );
            }
        }
        let back = self.agent_step && !self.finished && !self.uncertain;
        let start = Control::button("assembly-next", action, Button::Primary);
        footer
            .child(div().flex_1())
            .child(bind(
                cx,
                Control::button(
                    "assembly-back",
                    if back { "Back" } else { "Cancel" },
                    Button::Neutral,
                )
                .track(&self.safe),
                move |d, cx| {
                    if back {
                        d.agent_step = false;
                        d.error.clear();
                        d.focus = Some(d.name.read(cx).focus.clone());
                    } else {
                        d.close(cx);
                    }
                },
            ))
            .child(if self.fetching {
                start.disabled()
            } else {
                bind(cx, start, Self::next)
            })
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.busy.is_none()
            && let Some(handle) = self.focus.take()
        {
            handle.focus(window, cx);
        }
        let shelf =
            self.busy.is_none() && !self.ask_for_summary && !self.finished && !self.uncertain;
        let narrow = window.viewport_size().width < pixels(window, 790.);
        let mut main = column()
            .bg(rgb(PANEL))
            .border_b(units(6.))
            .border_color(rgb(MENU))
            .rounded(units(3.))
            .w(units(544.))
            .max_w_full()
            .flex_1();
        if self.busy == Some(Busy::Working) {
            main = main.child(self.working());
        } else if let Some(busy) = self.busy {
            main = main.child(div().p(units(40.)).child(match busy {
                Busy::Loading => "Loading…",
                Busy::Closing => "Closing…",
                _ => "Checking…",
            }));
        } else {
            let form = if self.uncertain {
                column()
                    .child(title("Checking session creation"))
                    .child(self.slug().to_owned())
            } else if self.finished {
                column().child(title("Session saved"))
            } else if self.picker.is_some() {
                self.picker(cx)
            } else if self.agent_step {
                self.agent(cx)
            } else {
                self.details(cx)
            };
            let mut body = column()
                .id("assembly-body")
                .flex_1()
                .overflow_y_scroll()
                .px(units(if narrow { 18. } else { 40. }))
                .py(units(32.))
                .child(form.flex_none());
            if narrow && shelf {
                body = body.child(
                    div()
                        .h(units(310.))
                        .flex_none()
                        .child(self.shelf(cx).h_full()),
                );
            }
            main = main.child(body);
            if !self.error.is_empty() {
                main = main.child(
                    div()
                        .id("assembly-error")
                        .max_h(units(80.))
                        .overflow_y_scroll()
                        .px(units(36.))
                        .py(units(8.))
                        .text_color(rgb(GOLD))
                        .child(self.error.clone()),
                );
            }
            main = main.child(self.footer(cx));
        }
        let wide = shelf && !narrow;
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000066))
            .flex()
            .items_center()
            .justify_center()
            .p(units(12.))
            .child(
                row()
                    .id("assembly")
                    .role(Role::Dialog)
                    .aria_label(self.label())
                    .gap_0()
                    .items_stretch()
                    .rounded(units(10.))
                    .shadow_lg()
                    .w(units(if wide { 940. } else { 560. }))
                    .max_w_full()
                    .h(units(540.))
                    .max_h_full()
                    .p(units(8.))
                    .bg(rgb(CHROME))
                    .child(main)
                    .when(wide, |el| {
                        el.child(self.shelf(cx).w(units(380.)).flex_none())
                    }),
            )
    }
}
