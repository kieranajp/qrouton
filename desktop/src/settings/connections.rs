use super::*;

impl Form {
    fn owner(&self, cx: &App) -> Option<String> {
        let name = self.new_owner.read(cx).text().trim();
        (!name.is_empty()
            && !name.contains([',', ' '])
            && !self
                .owners
                .iter()
                .any(|owner| owner.eq_ignore_ascii_case(name)))
        .then(|| name.into())
    }
    fn add_owner(&mut self, cx: &mut App) {
        if let Some(owner) = self.owner(cx) {
            self.owners.push(owner);
            self.new_owner
                .update(cx, |field, cx| field.set(String::new(), cx));
        }
    }
}
impl Settings {
    pub(super) fn add_owner(&mut self, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.form {
            f.add_owner(cx);
            cx.notify()
        }
    }
    fn credential(&self, cx: &mut Context<Self>) -> Div {
        let check = |primary| {
            Control::button(
                "github",
                strings::CHECK_AGAIN,
                if primary {
                    Button::Primary
                } else {
                    Button::Neutral
                },
            )
            .on_activate(cx.listener(|this, _, _, cx| this.github(cx)))
            .reveal(self.scroll())
        };
        let Some(status) = &self.github else {
            if let Some(error) = &self.github_error {
                return self
                    .flow()
                    .py(units(11.))
                    .child(warning(error.clone()))
                    .child(check(true));
            }
            return row()
                .min_h(units(54.))
                .child(secondary().child(strings::CHECKING_GITHUB));
        };
        let source = if status.state == "cli" {
            CLI
        } else {
            &status.variable
        };
        if status.check == "valid" {
            return self
                .flow()
                .min_h(units(54.))
                .py(units(11.))
                .child(icon(Icon::Done, DIM))
                .child(
                    column()
                        .when(!self.stacked, |d| d.flex_1())
                        .child(signed_in(&status.login))
                        .child(small().child(through(source))),
                )
                .child(check(false));
        }
        let (title, hint, cmd) = github_repair(status, source, &self.rpc.machine);
        let retry = check(true);
        let mut info = column().flex_1().child(title).child(small().child(hint));
        let mut actions = row().mt(units(9.)).flex_wrap().gap(units(8.));
        if let Some(cmd) = cmd {
            actions = actions.child(
                div()
                    .flex_1()
                    .min_w(units(210.))
                    .child(self.snippet("gh-help", cmd, cx)),
            )
        }
        info = info.child(actions.child(retry));
        row()
            .items_start()
            .gap(units(14.))
            .py(units(11.))
            .child(icon(Icon::Warning, GOLD))
            .child(info)
    }
    pub(super) fn connections(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let mut list = column()
            .gap(units(6.))
            .when(!self.stacked, |d| d.flex_none().w(units(300.)));
        for (index, owner) in f.owners.iter().enumerate() {
            list = list.child(
                row()
                    .pl(units(11.))
                    .pr(units(2.))
                    .h(units(30.))
                    .rounded(units(2.))
                    .bg(rgb(HOVER))
                    .child(div().flex_1().truncate().child(owner.clone()))
                    .child(
                        remove(("remove-owner", index), owner)
                            .on_activate(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = &mut this.form {
                                    f.owners.remove(index);
                                    cx.notify()
                                }
                            }))
                            .reveal(self.scroll()),
                    ),
            )
        }
        let add = Control::button("add-owner", ADD, Button::Neutral);
        let valid = f.owner(cx).is_some();
        list = list.child(row().child(f.new_owner.clone()).child(if valid {
            add.on_activate(cx.listener(|this, _, _, cx| this.add_owner(cx)))
                .reveal(self.scroll())
        } else {
            add.disabled()
        }));
        if !valid && !f.new_owner.read(cx).text().is_empty() {
            list = list.child(warning(OWNER_ERROR))
        }
        let owners = divider(self.setting(
            strings::SHOW_REPOS_FROM,
            if f.base.pinned.as_ref().is_some_and(|p| p.orgs) {
                PINNED_OWNERS
            } else {
                OWNERS_HINT
            },
        ))
        .items_start()
        .when(self.stacked, |d| d.items_stretch())
        .child(list);
        let body = section().child(group(GITHUB).child(self.credential(cx)).child(owners));
        let Some(linear) = f.base.linear.as_ref().filter(|_| self.here()) else {
            return body;
        };
        let show = Control::button(
            "show-linear",
            if f.config { HIDE_CONFIG } else { SHOW_CONFIG },
            Button::Neutral,
        )
        .latched(f.config)
        .on_activate(cx.listener(|this, _, _, cx| {
            if let Some(f) = &mut this.form {
                f.config = !f.config;
                cx.notify()
            }
        }))
        .reveal(self.scroll());
        let install = Control::button(
            "linear",
            if linear.replaces {
                strings::REPLACE_ENTRY
            } else {
                INSTALL
            },
            Button::Primary,
        );
        let installed = matches!(self.linear_result, Some(Ok(())));
        let actions = row()
            .gap(units(14.))
            .flex_none()
            .when(self.stacked, |d| d.flex_wrap())
            .when(installed, |d| {
                d.child(
                    row()
                        .child(icon(Icon::Done, GREEN))
                        .child(secondary().child(INSTALLED)),
                )
            })
            .child(show)
            .when(!installed, |d| {
                d.child(if self.installing {
                    install.busy()
                } else if !self.writable() || !linear.error.is_empty() {
                    install.disabled()
                } else {
                    install
                        .on_activate(cx.listener(|this, _, _, cx| this.install_linear(cx)))
                        .reveal(self.scroll())
                })
            });
        let mut block = group(LINEAR).child(
            self.setting(strings::START_FROM_ISSUE, LINEAR_HINT)
                .child(actions),
        );
        if !linear.error.is_empty() {
            block = block.child(warning(linear.error.clone()))
        }
        if let Some(Err(error)) = &self.linear_result {
            block = block.child(warning(error.clone()))
        }
        if f.config {
            block = block.child(
                detail()
                    .child(install_by_hand(&linear.path))
                    .child(self.snippet("copy-linear", &linear.snippet, cx)),
            )
        }
        body.child(block)
    }
}

fn install_by_hand(path: &str) -> Div {
    let text = by_hand(path);
    let ranges: Vec<_> = text
        .find(path)
        .map(|at| at..at + path.len())
        .into_iter()
        .collect();
    // The font only changes for a whole run, so the path needs a run of its own.
    let runs = ranges
        .clone()
        .into_iter()
        .map(|at| (at, Default::default()));
    small().child(
        gpui::StyledText::new(text)
            .with_highlights(runs)
            .with_font_family_overrides(ranges.into_iter().map(|at| (at, mono_font().family))),
    )
}

#[gpui::test]
fn adding_owners_preserves_order_and_rejects_empty_or_repeated_accounts(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| {
        let mut f = Form::new(Default::default(), cx);
        for owner in ["one", " two ", "ONE", " ", "three"] {
            f.new_owner
                .update(cx, |field, cx| field.set(owner.into(), cx));
            f.add_owner(cx)
        }
        assert_eq!(f.draft(cx).orgs, ["one", "two", "three"])
    })
}
