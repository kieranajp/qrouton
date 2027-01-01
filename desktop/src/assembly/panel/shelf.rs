use super::*;

const ROW: f32 = 36.;
const EDGE_HEIGHT: f32 = 5.;
const TRAY_GAP: f32 = 10.;

fn row_top(index: usize, picked: usize) -> f32 {
    ROW * index as f32
        + if picked > 0 && index >= picked {
            EDGE_HEIGHT + TRAY_GAP
        } else {
            0.
        }
}

impl Dialog {
    fn owners(&self, cx: &mut Context<Self>) -> Div {
        let owners = self.repos.owners();
        let checked: Vec<_> = owners
            .iter()
            .filter(|s| !self.repos.excluded.contains(**s))
            .copied()
            .collect();
        let caption = if checked.len() == owners.len() {
            strings::ALL_ORGS.into()
        } else if checked.is_empty() {
            strings::NO_ORGS.into()
        } else {
            checked.join(", ")
        };
        let open = matches!(self.menu, Some(Menu::Owners));
        let key = ui::MenuKey::default();
        let opener = dropdown("owners", caption.clone(), secondary().child(caption), open)
            .track(&self.owners_focus)
            .menu_key(&key);
        let mut panel = column().min_w_0().child(if owners.is_empty() {
            opener.disabled()
        } else {
            bind(cx, opener, |d, _| d.open_menu(Menu::Owners))
        });
        if open {
            let mut items: Vec<ControlAction> = Vec::new();
            for owner in owners {
                let key = owner.to_owned();
                items.push((
                    Control::checkbox_row(
                        format!("org-{owner}"),
                        key.clone(),
                        !self.repos.excluded.contains(owner),
                    )
                    .content(|d| {
                        d.w_full()
                            .h(units(MENU_ROW))
                            .px(units(MENU_INSET))
                            .gap(units(10.))
                    }),
                    Box::new(move |d, _| {
                        if !d.repos.excluded.remove(&key) {
                            d.repos.excluded.insert(key.clone());
                        }
                        d.highlighted = Some(0);
                        d.movement = None;
                        d.scroll.set_offset(Default::default());
                    }),
                ));
            }
            panel = panel.child(self.popup(key, cx, items));
        }
        panel
    }

    fn base(&self, pick: &v1::RepoPick, cx: &mut Context<Self>) -> Div {
        let base = if pick.base.is_empty() {
            self.repos
                .available
                .iter()
                .find(|r| id(r) == pick.id)
                .map(|r| r.default_branch.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(strings::DEFAULT_BASE)
        } else {
            pick.base.as_str()
        };
        let target = pick.id.clone();
        let open = matches!(&self.menu,Some(Menu::Bases(id,_)) if *id==target);
        let key = ui::MenuKey::default();
        let control = dropdown(
            format!("base-{target}"),
            strings::base_for(&target, base),
            small().child(base.to_owned()),
            open,
        )
        .track(
            self.base_focus
                .borrow_mut()
                .entry(target.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(true)),
        )
        .menu_key(&key);
        let mut panel =
            column()
                .min_w_0()
                .max_w(units(110.))
                .child(bind(cx, control, move |d, cx| d.bases(target.clone(), cx)));
        if open && let Some(Menu::Bases(id, branches)) = &self.menu {
            let mut items: Vec<ControlAction> = Vec::new();
            for branch in branches.iter().flatten() {
                let target = id.clone();
                let value = branch.clone();
                items.push((
                    Control::menu(
                        format!("branch-{branch}"),
                        value.clone(),
                        ui::MenuItem::Action,
                    )
                    .selected(branch == base),
                    Box::new(move |d, cx| {
                        if let Some(pick) = d.repos.input.repos.iter_mut().find(|p| p.id == target)
                        {
                            pick.base = value.clone();
                        }
                        d.dismiss_menu(cx);
                    }),
                ));
            }
            panel = panel.child(self.popup(key, cx, items));
        }
        panel
    }

    fn remove(&self, id: &str, cx: &mut Context<Self>) -> Action {
        let target = id.to_owned();
        bind(
            cx,
            symbol(
                format!("remove-{id}"),
                strings::remove_pick(id),
                Icon::Close,
            ),
            move |d, cx| d.toggle(target.clone(), cx),
        )
    }

    fn picked(&self, pick: &v1::RepoPick, cx: &mut Context<Self>) -> Div {
        let id = &pick.id;
        let editing = pick.role == "editing";
        let target = id.clone();
        let edit = Control::button(
            format!("edit-{id}"),
            strings::EDIT_REPO,
            if editing {
                Button::Editing
            } else {
                Button::Neutral
            },
        )
        .size(KeySize::Small)
        .named(strings::role_for(id, editing))
        .content(|el| el.aria_toggled(editing.into()));
        column()
            .flex_none()
            .bg(rgb(HOVER))
            .child(
                row()
                    .h(units(ROW))
                    .px(units(8.))
                    .child(repo_name(self.repos.display_name(id)).flex_1())
                    .child(self.base(pick, cx))
                    .child(bind(cx, edit, move |d, _| d.repos.flip(&target)).reveal(&self.scroll))
                    .child(self.remove(id, cx)),
            )
            .when_some(self.progress.failure(id), |el, message| {
                el.child(
                    secondary()
                        .px(units(8.))
                        .text_color(rgb(RED))
                        .child(message.to_owned()),
                )
            })
    }

    pub(super) fn picker(&self, cx: &mut Context<Self>) -> Div {
        let mut form = column()
            .gap(units(9.))
            .child(title(self.label()))
            .child(secondary().mb(units(9.)).child(self.session_name.clone()));
        if self.guiding() {
            form = form.child(
                PROSE
                    .apply(div())
                    .text_color(rgb(DIM))
                    .child(strings::SWITCH_DETAIL),
            );
            if self.asks {
                form = form.child(
                    secondary()
                        .debug_selector(|| "guided-warning".into())
                        .text_color(rgb(GOLD))
                        .child(strings::SWITCH_WARNING),
                );
            }
            if !(self.repos.held.is_empty() && self.repos.input.repos.is_empty()) {
                form = form.child(
                    BODY.apply(div())
                        .mt(units(22. - 9.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(BRIGHT))
                        .child(strings::REPOSITORIES),
                );
            }
        }
        let held = self
            .repos
            .held
            .iter()
            .map(|r| (&r.id, r.role == "editing", None));
        let proposed = self
            .repos
            .input
            .repos
            .iter()
            .map(|p| (&p.id, p.role == "editing", Some(p)));
        for (id, editable, pick) in held.chain(proposed) {
            let mut info = column()
                .min_w_0()
                .flex_1()
                .child(repo_name(self.repos.display_name(id)));
            if let Some(p) = pick {
                info = info.child(row().child(self.base(p, cx)));
            } else {
                info = info.child(small().child(strings::HELD));
            }
            let mut line = row()
                .bg(rgb(RAISED))
                .rounded_t(units(RADIUS))
                .pl(units(12.))
                .pr(units(8.))
                .py(units(4.))
                .min_h(units(48.))
                .child(info);
            if pick.is_some() || !editable {
                let editing = editable || self.repos.input.upgrades.contains(id);
                line = line.child(self.role(id, editing, cx));
            }
            if pick.is_some() {
                line = line.child(self.remove(id, cx));
            }
            let crust = div()
                .h(units(EDGE_HEIGHT))
                .rounded_b(units(RADIUS))
                .bg(rgb(FOOTER));
            form = form
                .child(column().flex_none().child(line).child(crust))
                .when_some(self.progress.failure(id), |el, message| {
                    el.child(secondary().text_color(rgb(RED)).child(message.to_owned()))
                });
        }
        form
    }

    fn role(&self, id: &str, editing: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let side = |label: &'static str, ink| ui::Side {
            id: format!("{label}-{id}").into(),
            label,
            name: format!("{id}, {label}").into(),
            ink,
        };
        ui::switch(
            format!("role-{id}"),
            strings::access_to(id),
            (gpui::Role::RadioGroup, gpui::Role::RadioButton),
            [
                side(strings::EDIT_REPO, GREEN),
                side(strings::READ_ONLY, READING),
            ],
            !editing,
            |control, read| {
                let target = id.to_owned();
                bind(cx, control, move |d, _| {
                    if read == editing {
                        d.repos.flip(&target)
                    }
                })
                .reveal(&self.body_scroll)
            },
        )
    }

    fn picked_summary(&self, cx: &mut Context<Self>) -> Div {
        let picks = &self.repos.input.repos;
        let names: Vec<_> = picks
            .iter()
            .map(|pick| self.repos.display_name(&pick.id))
            .collect();
        let (count, names) = (strings::picked_count(picks.len()), names.join(", "));
        let summary =
            Control::feature("picked", strings::picked_names(&count, &names)).content(|el| {
                el.w_full()
                    .h(units(ROW))
                    .px(units(12.))
                    .justify_start()
                    .gap(units(10.))
                    .child(repo_name(&count).flex_none())
                    .child(secondary().min_w_0().flex_1().truncate().child(names))
            });
        column()
            .flex_none()
            .mr(units(10.))
            .bg(rgb(HOVER))
            .child(bind(cx, summary, Self::clear_query))
            .child(div().h(units(EDGE_HEIGHT)).bg(rgb(BLUE)))
    }

    fn moving(&self, id: &str, i: usize, child: Div, cx: &gpui::App) -> AnyElement {
        if let Some(m) = &self.movement
            && !cx.reduce_motion()
            && self.query.is_empty()
            && let Some(&from) = m.before.get(id)
        {
            let dy = row_top(from, m.picked) - row_top(i, self.repos.input.repos.len());
            if dy == 0. {
                return child.into_any_element();
            }
            let changed = id == m.changed;
            let scroll = self.scroll.clone();
            return child
                .into_any_element()
                .with_animation(
                    format!("pick-{}-{id}", m.generation),
                    Animation::new(Duration::from_millis(200)),
                    move |child, t| {
                        let row = div()
                            .flex_none()
                            .relative()
                            .top(units(dy * (1. - t).powi(3)))
                            .child(child);
                        if t < 1.
                            && changed
                            && scroll.offset().y == gpui::px(0.)
                            && scroll
                                .bounds_for_item(i.max(from))
                                .is_some_and(|r| r.bottom() <= scroll.bounds().bottom())
                        {
                            gpui::deferred(row.bg(rgb(CHROME))).into_any_element()
                        } else {
                            row.into_any_element()
                        }
                    },
                )
                .into_any_element();
        }
        child.into_any_element()
    }

    pub(super) fn shelf(&self, cx: &mut Context<Self>) -> Div {
        let refresh = symbol("repos-refresh", strings::REFRESH_REPOS, Icon::Refresh);
        let mut content = column()
            .pl(units(22.))
            .pr(units(12.))
            .pt(units(14.))
            .child(
                column()
                    .flex_none()
                    .h(units(34.))
                    .child(self.search.clone()),
            )
            .child(
                row()
                    .flex_none()
                    .h(units(44.))
                    .child(self.owners(cx))
                    .child(div().flex_1())
                    .when(self.repos.refreshing, |el| {
                        el.child(secondary().child(strings::REFRESHING))
                    })
                    .when(
                        !self.repos.refreshing && !self.repos.refresh_error.is_empty(),
                        |el| {
                            let reason = &self.repos.refresh_error;
                            el.child(
                                secondary()
                                    .id("repos-refresh-failed")
                                    .debug_selector(|| "repos-refresh-failed".into())
                                    .role(gpui::Role::Alert)
                                    .aria_label(format!("{}. {reason}", strings::NOT_REFRESHED))
                                    .tip(reason.clone())
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(units(7.))
                                    .whitespace_nowrap()
                                    .text_color(rgb(GOLD))
                                    .child(icon(Icon::Warning, GOLD).size(units(13.)))
                                    .child(strings::NOT_REFRESHED),
                            )
                        },
                    )
                    .child(if self.repos.refreshing {
                        refresh.disabled()
                    } else {
                        bind(cx, refresh, Dialog::refresh_repos)
                    }),
            );
        let picks = &self.repos.input.repos;
        let mut list = column()
            .id("repository-list")
            .track_scroll(&self.scroll)
            .mt(units(4.))
            .pr(units(10.))
            .flex_1()
            .overflow_y_scroll();
        let mut picked = 0;
        if self.picker.is_none() && !picks.is_empty() {
            if self.show_tray() {
                for (i, pick) in picks.iter().enumerate() {
                    list = list.child(self.moving(&pick.id, i, self.picked(pick, cx), cx));
                }
                picked = picks.len();
                let crust = div()
                    .flex_none()
                    .h(units(EDGE_HEIGHT))
                    .mb(units(TRAY_GAP))
                    .bg(rgb(BLUE));
                let first = self.movement.as_ref().is_some_and(|m| m.picked == 0);
                list = list.child(if first && !cx.reduce_motion() {
                    crust
                        .with_animation(
                            "first-crust",
                            Animation::new(Duration::from_millis(120)),
                            |crust, t| crust.opacity(1. - (1. - t).powi(2)),
                        )
                        .into_any_element()
                } else {
                    crust.into_any_element()
                });
            } else {
                content = content.child(self.picked_summary(cx));
            }
        }
        let available = self.candidates();
        let fetching = self.repos.refreshing && self.repos.available.is_empty();
        if available.is_empty() && picked == 0 && !fetching {
            list = list.child(secondary().child(if self.repos.available.is_empty() {
                strings::NO_REPOS
            } else {
                strings::NO_MATCHES
            }));
        }
        for (i, id) in available.into_iter().enumerate() {
            let target = id.clone();

            let (owner, name) = id.split_once('/').unwrap_or(("", &id));
            let held = self.repos.held.iter().any(|r| r.id == id);
            let checked = held || picks.iter().any(|p| p.id == id);
            let active = Some(i) == self.highlighted && !self.query.is_empty();
            let control = Control::feature(format!("pick-{id}"), id.clone())
                .hovered(rgb(SESSION_SELECTED))
                .content(|el| {
                    el.w_full()
                        .h(units(ROW))
                        .justify_start()
                        .gap_0()
                        .px(units(12.))
                        .aria_toggled(checked.into())
                        .when(active, |el| el.bg(rgb(SESSION_SELECTED)))
                        .child(
                            div()
                                .max_w(gpui::relative(0.45))
                                .truncate()
                                .text_color(rgb(QUIET))
                                .child(format!("{owner}/")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(rgb(if checked { QUIET } else { TEXT }))
                                .child(name.to_owned()),
                        )
                        .child(
                            icon(
                                if checked { Icon::Done } else { Icon::Plus },
                                if checked { BLUE } else { DIM },
                            )
                            .size(units(14.)),
                        )
                });
            let link = if held {
                control
                    .quiet_when(true)
                    .content(|el| el.aria_description(strings::HELD))
                    .inert()
            } else {
                bind(cx, control, move |d, cx| d.toggle(target.clone(), cx)).reveal(&self.scroll)
            };
            list = list.child(self.moving(&id, i + picked, div().flex_none().child(link), cx));
        }
        content.child(list)
    }
}
