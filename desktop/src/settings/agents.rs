use super::*;
use std::collections::BTreeMap;

type Overrides = BTreeMap<String, Vec<String>>;

fn parse(raw: &str) -> Result<Overrides, ()> {
    if raw.trim().is_empty() {
        return Ok(Overrides::new());
    }
    serde_json::from_str::<Overrides>(raw)
        .map_err(|_| ())
        .and_then(|values| {
            if values
                .values()
                .any(|v| v.first().is_none_or(String::is_empty))
            {
                Err(())
            } else {
                Ok(values)
            }
        })
}

pub(super) struct Commands {
    pub(super) raw: Entity<Input>,
    pub(super) fields: Vec<(String, Entity<Input>)>,
    advanced: bool,
}
impl Commands {
    pub(super) fn new(base: &v1::SettingsView, cx: &mut App) -> Self {
        let raw =
            cx.new(|cx| Input::new(strings::START_COMMANDS, base.launch.clone(), cx).multiline());
        let fields = base
            .runners
            .iter()
            .map(|runner| (runner.id.clone(), text(DEFAULT, String::new(), cx)))
            .collect();
        let mut commands = Self {
            raw,
            fields,
            advanced: true,
        };
        commands.toggle(cx);
        commands
    }
    fn toggle(&mut self, cx: &mut App) {
        if self.advanced {
            let Ok(values) = parse(self.raw.read(cx).text()) else {
                return;
            };
            for (id, field) in &self.fields {
                let args = values.get(id).map(Vec::as_slice).unwrap_or_default();
                let Ok(command) = shlex::try_join(args.iter().map(String::as_str)) else {
                    return;
                };
                field.update(cx, |field, cx| field.set(command, cx))
            }
        } else {
            let Ok(value) = self.value(cx) else { return };
            self.raw.update(cx, |e, cx| e.set(value, cx));
        }
        self.advanced = !self.advanced;
    }
    fn args(field: &Entity<Input>, cx: &App) -> Result<Option<Vec<String>>, ()> {
        let input = field.read(cx).text();
        if input.is_empty() {
            return Ok(None);
        }
        let args = shlex::split(input).ok_or(())?;
        if args.first().is_none_or(String::is_empty) {
            return Err(());
        }
        Ok(Some(args))
    }
    pub(super) fn value(&self, cx: &App) -> Result<String, ()> {
        let raw = self.raw.read(cx).text();
        let original = parse(raw)?;
        if self.advanced {
            return Ok(raw.into());
        }
        let mut values = original.clone();
        for (id, field) in &self.fields {
            match Self::args(field, cx)? {
                None => {
                    values.remove(id);
                }
                Some(args) => {
                    values.insert(id.clone(), args);
                }
            }
        }
        if values == original {
            Ok(raw.into())
        } else if values.is_empty() {
            Ok(String::new())
        } else {
            serde_json::to_string_pretty(&values).map_err(|_| ())
        }
    }
}
impl Settings {
    pub(super) fn profiles(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let ticket = self.next_probe();
        self.profile_error = None;
        self.statuses = None;
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                Ok(ProfileServiceClient::new(rpc.channel)
                    .view(rpc.identity.request(v1::ProfileServiceViewRequest {}))
                    .await?
                    .into_inner()
                    .view)
            },
            move |this, r, cx| {
                if !this.current(ticket) {
                    return;
                }
                match r {
                    Ok(Some(view)) => this.profiles = Some(view),
                    Ok(None) => {
                        this.profile_error = Some(strings::UNAVAILABLE.into());
                        return;
                    }
                    Err(e) => {
                        this.profile_error = Some(e);
                        return;
                    }
                }
                request(
                    cx,
                    &this.rpc,
                    |rpc| async move {
                        Ok(ProfileServiceClient::new(rpc.channel)
                            .status(rpc.identity.request(v1::ProfileServiceStatusRequest {}))
                            .await?
                            .into_inner()
                            .statuses)
                    },
                    move |this, result, _| {
                        if this.current(ticket) {
                            match result {
                                Ok(statuses) => this.statuses = Some(statuses),
                                Err(e) => this.profile_error = Some(e),
                            }
                        }
                    },
                )
            },
        );
    }
    fn sign_in(&self, id: &str, profile: &str) -> (String, bool) {
        let Some(statuses) = &self.statuses else {
            return (
                if self.profile_error.is_some() {
                    UNKNOWN
                } else {
                    CHECKING
                }
                .into(),
                false,
            );
        };
        let status = statuses
            .iter()
            .find(|s| s.runner == id && s.profile == profile);
        match status {
            Some(s) if s.state == "signed-out" => (SIGNED_OUT.into(), true),
            Some(s) if s.state == "signed-in" => (signed_in(&s.email), false),
            _ => (UNKNOWN.into(), false),
        }
    }
    fn account(&self, id: &str, profile: Option<&v1::ProfileRow>) -> Div {
        let (status, out) = self.sign_in(id, profile.map_or("", |p| &p.id));
        let info = if let Some(p) = profile {
            column()
                .child(p.label.clone())
                .child(code(p.dir.clone()))
                .child(small().child(usage(p.sessions, p.uncounted)))
        } else {
            column().child(DEFAULT).child(small().child(USUAL))
        };
        self.flow()
            .py(units(10.))
            .when(profile.is_some(), divider)
            .child(info.when(!self.stacked, |d| d.flex_1()))
            .child(
                row()
                    .min_w_0()
                    .text_color(rgb(if out { GOLD } else { DIM }))
                    .child(icon(
                        if out {
                            Icon::Alert
                        } else if status.starts_with(SIGNED_IN) {
                            Icon::Done
                        } else {
                            Icon::Working
                        },
                        if out { GOLD } else { DIM },
                    ))
                    .child(div().min_w_0().child(status)),
            )
    }
    pub(super) fn agents(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let mut body = column().flex_none();
        if let Some(error) = &self.profile_error {
            body = body.child(
                self.flow().child(warning(error.clone())).child(
                    Control::button("retry-profiles", strings::CHECK_AGAIN, Button::Neutral)
                        .on_activate(cx.listener(|this, _, _, cx| this.profiles(cx))),
                ),
            )
        }
        for (index, runner) in f.base.runners.iter().enumerate() {
            let open = f.expanded == Some(index);
            let profiles = self
                .profiles
                .as_ref()
                .and_then(|v| v.runners.iter().find(|r| r.id == runner.id));
            let field = &f.commands.fields[index].1;
            let custom = !field.read(cx).text().is_empty();
            let invalid = !f.commands.advanced && Commands::args(field, cx).is_err();
            let (summary, out) = if invalid {
                (ARGS_ERROR.into(), true)
            } else if let Some(r) = profiles {
                if let Some(p) = r.profiles.iter().find(|p| self.sign_in(&r.id, &p.id).1) {
                    (signed_out(&p.label), true)
                } else if r.profiles.is_empty() {
                    self.sign_in(&r.id, "")
                } else {
                    (profiles_count(r.profiles.len() + 1), false)
                }
            } else if self.profiles.is_none() && self.profile_error.is_none() {
                (CHECKING.into(), false)
            } else {
                (
                    if custom {
                        CUSTOM_COMMAND
                    } else {
                        DEFAULT_COMMAND
                    }
                    .into(),
                    false,
                )
            };
            let key = Control::feature(("runner", index), runner.label.clone()).content(|d| {
                d.aria_expanded(open)
                    .px_0()
                    .w_full()
                    .h(units(46.))
                    .justify_start()
                    .child(icon(if open { Icon::Down } else { Icon::Right }, DIM))
                    .child(heading(Metrics(16., 22.)).child(runner.label.clone()))
                    .when(!open, |d| {
                        d.child(
                            small()
                                .flex_1()
                                .truncate()
                                .text_right()
                                .text_color(rgb(if out { GOLD } else { DIM }))
                                .child(summary),
                        )
                    })
            });
            body = body.child(
                column().when(index > 0, divider).child(
                    key.on_activate(cx.listener(move |this, _, _, cx| {
                        if let Some(f) = &mut this.form {
                            f.expanded = (!open).then_some(index);
                            cx.notify()
                        }
                    }))
                    .reveal(self.scroll()),
                ),
            );
            if open {
                let mut pane = detail().pt(units(2.)).pb(units(17.)).mb(units(16.)).gap_0();
                if let Some(r) = profiles {
                    if !r.warning.is_empty() {
                        pane = pane.child(warning(r.warning.clone()))
                    }
                    pane = pane.child(self.account(&r.id, None));
                    for profile in &r.profiles {
                        pane = pane.child(self.account(&r.id, Some(profile)))
                    }
                    pane = pane.child(
                        divider(column())
                            .py(units(12.))
                            .gap(units(6.))
                            .child(small().child(MANAGE))
                            .child(self.snippet("copy-wails", WAILS, cx)),
                    );
                }
                if !f.commands.advanced {
                    let mut line = row().child(div().flex_1().child(START));
                    if custom {
                        let target = field.clone();
                        line = line.child(
                            Control::button(("reset-command", index), RESET, Button::Neutral)
                                .on_activate(move |_, _, cx| {
                                    target.update(cx, |field, cx| field.set(String::new(), cx))
                                })
                                .reveal(self.scroll()),
                        )
                    }
                    pane = pane.child(
                        column()
                            .when(profiles.is_some(), divider)
                            .pt(units(11.))
                            .gap(units(6.))
                            .child(line)
                            .child(mono(row()).child(field.clone()))
                            .when(invalid, |d| d.child(warning(ARGS_ERROR))),
                    );
                }
                body = body.child(pane);
            }
        }
        let advanced = f.commands.advanced;
        let key = Control::disclosure("advanced-launch", ADVANCED, ADVANCED, advanced);
        body = body.child(
            divider(row())
                .pt(units(9.))
                .child(if f.commands.value(cx).is_err() {
                    key.disabled()
                } else {
                    key.on_activate(cx.listener(|this, _, _, cx| {
                        if let Some(f) = &mut this.form {
                            f.commands.toggle(cx);
                            cx.notify()
                        }
                    }))
                    .reveal(self.scroll())
                }),
        );
        if advanced {
            body = body.child(
                detail()
                    .child(small().child(strings::START_COMMANDS_HINT))
                    .child(mono(row()).child(f.commands.raw.clone()))
                    .when(f.commands.value(cx).is_err(), |d| {
                        d.child(warning(JSON_ERROR))
                    }),
            )
        }
        body
    }
}

#[gpui::test]
fn overrides_preserve_unknown_commands_quoted_and_empty_arguments_and_reject_open_quotes(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| {
        let view = v1::SettingsView {
            launch: r#"{ "a": ["run","a b","a'b",""], "other": ["x"] }"#.into(),
            runners: ["a", "b"]
                .map(|id| v1::RunnerLegend {
                    id: id.into(),
                    label: id.into(),
                })
                .to_vec(),
            ..Default::default()
        };
        let mut f = Form::new(view.clone(), cx);
        assert_eq!(f.draft(cx), input_from(&view));
        let commands = &mut f.commands;
        commands.fields[1]
            .1
            .update(cx, |field, cx| field.set("cmd 'one two' ''".into(), cx));
        let parsed = parse(&commands.value(cx).unwrap()).unwrap();
        assert_eq!(parsed["a"], ["run", "a b", "a'b", ""]);
        assert_eq!(parsed["b"], ["cmd", "one two", ""]);
        assert_eq!(parsed["other"], ["x"]);
        commands.fields[0]
            .1
            .update(cx, |field, cx| field.set(String::new(), cx));
        commands.toggle(cx);
        assert!(commands.advanced);
        assert!(
            !parse(commands.raw.read(cx).text())
                .unwrap()
                .contains_key("a")
        );
        commands.raw.update(cx, |field, cx| {
            field.set(r#"{"b":["new"],"other":["z"]}"#.into(), cx)
        });
        commands.toggle(cx);
        assert_eq!(commands.fields[1].1.read(cx).text(), "new");
        commands.fields[1]
            .1
            .update(cx, |field, cx| field.set("cmd '".into(), cx));
        assert!(commands.value(cx).is_err());
    })
}
