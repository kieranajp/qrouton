use super::*;

impl Dialog {
    pub(super) fn suggest_ticket(&self, cx: &gpui::App) -> bool {
        let name = self.name.read(cx).text().trim();
        (name.contains('-') || name.contains('#') || name.contains("://"))
            && Source::Name.resolve(name, Some("owner/repo")).is_ok()
    }

    pub(super) fn details(&self, window: &Window, reveal: bool, cx: &mut Context<Self>) -> Div {
        let field = |id: &'static str, input: &Entity<Input>, cx: &gpui::App| {
            let field = column().id(id).flex_none().child(input.clone());
            if reveal && input.read(cx).focus.is_focused(window) {
                ui::reveal_on_focus(field, self.body_scroll.clone())
            } else {
                field
            }
        };
        let mut line = row().flex_wrap();
        let name = column()
            .min_w_0()
            .flex_1()
            .h_full()
            .child(self.name.clone());
        let name = if self.source == Source::Name {
            row().h(units(50.)).flex_none().child(name)
        } else {
            self.ticket_field(name, window, cx)
        };
        let mut form = column().gap(units(12.)).child(title(strings::WHAT));
        if !self.ticket.is_empty() {
            let (key, source) = ticket_info(&self.ticket);
            line = line.child(mono(small()).text_color(rgb(LAVENDER)).child(key));
            if self.fetching {
                line = line.child(strings::LOADING);
            } else {
                if self.ticket_error.is_empty() {
                    line = line.child(secondary().flex_1().child(strings::filled_from(source)));
                } else {
                    line = line
                        .child(icon(Icon::Warning, GOLD))
                        .child(
                            secondary()
                                .flex_1()
                                .min_w_0()
                                .text_color(rgb(GOLD))
                                .child(self.ticket_error.clone()),
                        )
                        .child(button(cx, "ticket-retry", strings::TRY_AGAIN, |d, cx| {
                            d.fetch(d.ticket.clone(), cx)
                        }));
                }
                if self.seed.ticket.is_empty() {
                    line = line.child(bind(
                        cx,
                        symbol("ticket-clear", strings::CLEAR_TICKET, Icon::Close),
                        |d, cx| {
                            d.github = None;
                            d.ticket.clear();
                            d.ticket_error.clear();
                            d.preview(cx);
                        },
                    ));
                }
            }
        } else if self.suggest_ticket(cx) {
            let text = self.name.read(cx).text().trim();
            let url = Source::Name.resolve(text, Some("owner/repo")).unwrap();
            let (key, source) = ticket_info(&url);
            let key = if key.contains("owner/repo") {
                text
            } else {
                &key
            };
            line = line.child(button(
                cx,
                "ticket-load",
                strings::load_from(key, source),
                Self::resolve,
            ));
        } else if self.name.read(cx).text().is_empty() {
            line = line.child(secondary().child(strings::TICKET_FROM));
            for (source, label) in [
                (Source::Linear, strings::LINEAR),
                (Source::GitHub, strings::GITHUB),
            ] {
                line = line.child(button(cx, label, label, move |d, cx| {
                    d.choose_source(source, cx)
                }));
            }
        }
        form = form.child(name.mt(units(14.)));
        if !self.ticket.is_empty()
            || self.suggest_ticket(cx)
            || self.source == Source::Name && self.name.read(cx).text().is_empty()
        {
            form = form.child(line);
        }
        form = form.child(field("description", &self.description, cx).h(units(106.)));
        if !self.preview.is_empty() && !self.name.read(cx).text().is_empty() {
            form = form.child(
                row()
                    .child(
                        mono(small())
                            .min_w_0()
                            .truncate()
                            .child(self.preview.clone()),
                    )
                    .child(button(
                        cx,
                        "branch-change",
                        if self.editing_branch {
                            strings::FINISH_BRANCH
                        } else {
                            strings::CHANGE_BRANCH
                        },
                        |d, _| {
                            d.editing_branch = !d.editing_branch;
                        },
                    )),
            );
        }
        if self.editing_branch {
            let mut prefixes = row().flex_wrap();
            for (i, prefix) in self.prefixes.iter().enumerate() {
                prefixes = prefixes.child(bind(
                    cx,
                    Control::button(("prefix", i), prefix.clone(), Button::Neutral)
                        .value()
                        .size(KeySize::Small)
                        .selected(self.prefix == i),
                    move |d, cx| {
                        d.prefix = i;
                        d.preview(cx);
                    },
                ));
            }
            form = form
                .child(prefixes)
                .child(field("branch", &self.branch, cx));
        }
        form
    }

    /// One field that holds the ticket's source, repository and number with their controls.
    fn ticket_field(&self, number: Div, window: &Window, cx: &mut Context<Self>) -> Div {
        let github = self.source == Source::GitHub;
        let tag = SIDEBAR
            .apply(mono(div()))
            .flex_none()
            .px(units(7.))
            .py(units(2.))
            .rounded(units(BADGE_RADIUS))
            .bg(rgb(BLUE))
            .text_color(rgb(ON_TAG))
            .font_weight(FontWeight::BOLD)
            .child(if github {
                strings::GITHUB
            } else {
                strings::LINEAR
            });
        ui::field_group(self.name.read(cx).focus.is_focused(window))
            .child(tag)
            .when(github, |el| el.child(self.issue_menu(cx)))
            .child(number)
            .child(button(cx, "load", strings::LOAD, Self::resolve))
            .child(bind(
                cx,
                symbol("as-name", strings::AS_NAME, Icon::Close),
                |d, cx| d.choose_source(Source::Name, cx),
            ))
    }

    fn issue_menu(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.issue_repo();
        let short = chosen.map_or(strings::CHOOSE_REPO, |id| self.repos.display_name(id));
        let name = chosen.unwrap_or(strings::CHOOSE_REPO).to_owned();
        let open = matches!(self.menu, Some(Menu::Issue(_)));
        let key = ui::MenuKey::default();
        let caption = BODY.apply(div()).text_color(rgb(TEXT));
        let opener = dropdown("issue-repo", name, caption.child(short.to_owned()), open)
            .content(|el| el.aria_description(strings::ISSUE_REPO))
            .track(&self.issue_focus)
            .menu_key(&key);
        let mut menu = column()
            .flex_none()
            .max_w(units(150.))
            .child(bind(cx, opener, |d, cx| {
                d.choose_issue_repo(d.issue_focus.clone(), cx)
            }));
        if open {
            let mut items: Vec<ControlAction> = Vec::new();
            for id in self.issue_repos(cx) {
                let row = Control::menu(format!("issue-{id}"), id.clone(), ui::MenuItem::Action)
                    .selected(chosen == Some(&*id));
                items.push((row, Box::new(move |d, cx| d.choose_issue(id.clone(), cx))));
            }
            menu = menu.child(self.popup(key, cx, items));
        }
        menu
    }

    pub(super) fn agent(&self, cx: &mut Context<Self>) -> Div {
        let mut form = column().gap(units(12.)).child(title(strings::WHO));
        if let Some(selected) = self.runners.get(self.runner) {
            let open = matches!(self.menu, Some(Menu::Runners));
            let key = ui::MenuKey::default();
            let select = Control::select("runner", runner_name(selected))
                .latched(open)
                .track(&self.agent_focus)
                .menu_key(&key);
            let mut runner =
                column()
                    .w(units(200.))
                    .max_w_full()
                    .child(bind(cx, select, |d, _| d.open_menu(Menu::Runners)));
            if open {
                let mut items: Vec<ControlAction> = Vec::new();
                for (i, r) in self.runners.iter().enumerate() {
                    let key = format!("runner-{}/{}", r.id, r.profile);
                    let (id, profile) = (r.id.clone(), r.profile.clone());
                    items.push((
                        Control::menu(key, runner_name(r), ui::MenuItem::Action)
                            .selected(i == self.runner),
                        Box::new(move |d, cx| {
                            // The list can change between two frames, so the position may not hold.
                            if let Some(i) = d.runners.iter().position(|r| {
                                (r.id.as_str(), r.profile.as_str()) == (&*id, &*profile)
                            }) {
                                d.runner = i;
                                d.replaced = false;
                            }
                            d.dismiss_menu(cx);
                        }),
                    ));
                }
                runner = runner.child(self.popup(key, cx, items));
            }
            let status = self
                .accounts
                .iter()
                .find(|r| r.runner == selected.id && r.profile == selected.profile);
            let detail = match status {
                Some(s) if s.state == "signed-in" && !s.email.is_empty() => s.email.as_str(),
                Some(s) if s.state == "signed-in" => strings::SIGNED_IN,
                Some(s) if s.state == "signed-out" => strings::SIGNED_OUT,
                _ => strings::UNKNOWN_SIGN_IN,
            };

            form = form.child(
                row()
                    .mt(units(14.))
                    .mb(units(if self.replaced { 0. } else { 20. }))
                    .gap(units(14.))
                    .flex_wrap()
                    .child(runner)
                    .child(
                        Control::button(
                            "manage-accounts",
                            strings::MANAGE_ACCOUNTS,
                            Button::Neutral,
                        )
                        .size(KeySize::Small)
                        .on_activate(cx.listener(|_, _, window, cx| {
                            if let Some(handle) = window.window_handle().downcast() {
                                cx.emit(Manage(handle));
                            }
                        })),
                    )
                    .child(
                        secondary()
                            .text_color(rgb(if detail == strings::SIGNED_OUT {
                                GOLD
                            } else {
                                DIM
                            }))
                            .child(detail.to_owned()),
                    ),
            );
        } else {
            form = form.child(strings::NO_RUNNERS);
        }
        if self.replaced {
            form = form.child(
                div()
                    .id("account-deleted")
                    .debug_selector(|| "account-deleted".into())
                    .role(gpui::Role::Status)
                    .aria_label(strings::ACCOUNT_DELETED)
                    .mb(units(20.))
                    .text_color(rgb(GOLD))
                    .child(strings::ACCOUNT_DELETED),
            );
        }
        for (guided, label, desc) in [
            (true, strings::GUIDED, strings::GUIDED_DETAIL),
            (false, strings::OPEN_ENDED, strings::OPEN_DETAIL),
        ] {
            let selected = self.guided == guided;
            let stages: &[u32] = if guided {
                &[RESEARCH, PLAN, GREEN]
            } else {
                &[ON_KEY]
            };
            let (fill, edge) = if selected {
                ((rgb(SELECTION), rgb(SELECTION)), BLUE)
            } else {
                ((rgb(HOVER), rgb(RAISED)), RAIL)
            };
            let face = column()
                .min_h(units(65.))
                .justify_center()
                .gap(units(5.))
                .px(units(14.))
                .py(units(10.))
                .child(
                    row()
                        .w_full()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label)
                        .child(div().flex_1())
                        .children(stages.iter().map(|&c| div().size(units(9.)).bg(rgb(c)))),
                )
                .child(div().text_color(rgb(ON_KEY)).child(desc));
            let control = Control::raised(label, label, face, fill, edge).selected(selected);
            form = form
                .child(bind(cx, control, move |d, _| d.guided = guided).reveal(&self.body_scroll));
        }
        form
    }
}

fn runner_name(r: &v1::Runner) -> String {
    let profile = if r.profile_label.is_empty() {
        &r.profile
    } else {
        &r.profile_label
    };
    if profile.is_empty() {
        r.label.clone()
    } else {
        format!("{}, {profile}", r.label)
    }
}

fn ticket_info(url: &str) -> (String, &'static str) {
    if let Some((_, key)) = url.split_once("/issue/") {
        (key.split('/').next().unwrap_or(key).into(), strings::LINEAR)
    } else if let Some((repo, number)) = url.split_once("/issues/") {
        (
            format!(
                "{}#{number}",
                repo.split_once("github.com/")
                    .map_or(repo, |(_, name)| name)
            ),
            strings::GITHUB,
        )
    } else {
        (url.to_owned(), strings::LOAD_TICKET)
    }
}
