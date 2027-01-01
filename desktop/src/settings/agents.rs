use super::*;

/// An empty text has no commands of its own.
pub(super) fn json(values: &Overrides) -> String {
    if values.is_empty() {
        return String::new();
    }
    serde_json::to_string_pretty(values).unwrap_or_default()
}

pub(super) fn joined(args: &[String]) -> String {
    shlex::try_join(args.iter().map(String::as_str)).unwrap_or_default()
}

pub(super) fn parse(raw: &str) -> Result<Overrides, ()> {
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
    pub(super) advanced: bool,
    /// What the user last saw saved, for the fields and for the box.
    pub(super) seen: Overrides,
    pub(super) raw_seen: String,
}
impl Commands {
    pub(super) fn field(runner: &v1::RunnerLegend, cx: &mut App) -> Entity<Input> {
        let hint = match runner.default_command.as_str() {
            "" => DEFAULT.to_owned(),
            command => command.to_owned(),
        };
        cx.new(|cx| Input::setting(START, String::new(), cx).hint(hint))
    }
    pub(super) fn new(base: &v1::SettingsView, cx: &mut App) -> Self {
        let raw =
            cx.new(|cx| Input::new(strings::START_COMMANDS, base.launch.clone(), cx).multiline());
        let fields = base
            .runners
            .iter()
            .map(|runner| (runner.id.clone(), Self::field(runner, cx)))
            .collect();
        let mut commands = Self {
            raw,
            fields,
            advanced: true,
            seen: Overrides::new(),
            raw_seen: base.launch.clone(),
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
            self.seen = parse(&self.raw_seen).unwrap_or_default();
        } else {
            let Ok(value) = self.value(cx) else { return };
            self.raw.update(cx, |e, cx| e.set(value, cx));
            // A field may hold a value that another window has changed since.
            let mut seen = parse(&self.raw_seen).unwrap_or_default();
            for (id, _) in &self.fields {
                match self.seen.get(id) {
                    Some(args) => _ = seen.insert(id.clone(), args.clone()),
                    None => _ = seen.remove(id),
                }
            }
            if parse(&self.raw_seen).as_ref() != Ok(&seen) {
                self.raw_seen = json(&seen);
            }
        }
        self.advanced = !self.advanced;
    }
    pub(super) fn args(field: &Entity<Input>, cx: &App) -> Result<Option<Vec<String>>, ()> {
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
        } else {
            Ok(json(&values))
        }
    }
}
impl Settings {
    pub(super) fn profiles(&mut self, cx: &mut Context<Self>) {
        if !self.rpc.active() || self.accounts.saving {
            return;
        }
        let ticket = self.accounts.next_probe();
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
                if !this.accounts.current(ticket) || !this.rpc.active() {
                    return;
                }
                match r {
                    Ok(Some(view)) => {
                        this.accounts.refreshed(&view);
                        this.profiles = Some(view);
                        this.suggest(cx)
                    }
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
                        if this.accounts.current(ticket) && this.rpc.active() {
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
    pub(super) fn sign_in(&self, id: &str, profile: &str) -> (String, bool) {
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
    pub(super) fn agents(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let mut body = column().flex_none();
        if let Some(error) = self
            .profile_error
            .as_ref()
            .or(self.accounts.notice.as_ref())
        {
            body = body.child(
                self.flow().child(warning(error.clone())).child(
                    Control::button("retry-profiles", strings::CHECK_AGAIN, Button::Neutral)
                        .on_activate(cx.listener(|this, _, _, cx| {
                            this.accounts.notice = None;
                            this.profiles(cx)
                        })),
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
            let target = Target::Command(runner.id.clone());
            let (summary, out) = if self.troubled(&target) {
                (NOT_SAVED.into(), true)
            } else if self.accounts.editing(&runner.id) {
                (RESUME_PROFILE.into(), false)
            } else if invalid {
                (ARGS_ERROR.into(), true)
            } else if let Some(r) = profiles {
                if let Some(p) = r.profiles.iter().find(|p| self.sign_in(&r.id, &p.id).1) {
                    (signed_out(&p.label), true)
                } else if r.profiles.is_empty() || self.sign_in(&r.id, "").1 {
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
                            secondary()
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
                    pane = pane.child(self.profile_rows(r, cx));
                }
                if !f.commands.advanced {
                    let mut line = row().child(div().flex_1().child(START));
                    if custom {
                        let (own, target) = (field.clone(), target.clone());
                        line = line.child(
                            Control::button(("reset-command", index), RESET, Button::Neutral)
                                .on_activate(cx.listener(move |this, _, _, cx| {
                                    own.update(cx, |field, cx| field.set(String::new(), cx));
                                    this.commit(&target, true, cx);
                                }))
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
                            .when(invalid, |d| d.child(warning(ARGS_ERROR)))
                            .children(self.trouble(&target, cx)),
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
                        this.commit_all(cx);
                        if let Some(f) = &mut this.form {
                            f.commands.toggle(cx);
                            // The box now holds what the fields could not save.
                            this.troubles
                                .retain(|t| !matches!(t.target, Target::Command(_)));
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
        body = body.children(self.trouble(&Target::Json, cx));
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
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        };
        let mut f = Form::new(view.clone(), cx);
        assert!(f.unsaved(cx).is_empty());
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

/// Catches a shown default being saved as an override, or an older daemon leaving the field blank.
#[gpui::test]
fn a_default_command_is_shown_and_never_saved(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let runner = |id: &str, command: &str| v1::RunnerLegend {
            id: id.into(),
            label: id.into(),
            default_command: command.into(),
        };
        let view = v1::SettingsView {
            runners: vec![runner("a", "a --flag"), runner("b", "")],
            ..Default::default()
        };
        let mut f = Form::new(view.clone(), cx);
        for (field, hint) in f.commands.fields.iter().zip(["a --flag", DEFAULT]) {
            let field = field.1.read(cx);
            assert_eq!((field.text(), field.placeholder()), ("", hint));
        }
        assert!(f.unsaved(cx).is_empty());
        f.commands.toggle(cx);
        f.commands.toggle(cx);
        assert!(f.unsaved(cx).is_empty());
    })
}
