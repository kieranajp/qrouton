use crate::{
    commands::Shortcut,
    frame, platform,
    session::{Action, Mode, Rpc, State, Zoom},
    setup::{Input, Placement, folder, load, orgs, request, text, traverse},
    shortcuts, strings,
    theme::*,
    ui::{Button, Control},
    window::Workbench,
};
use gpui::{
    App, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle, KeyDownEvent, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use qrouton_rpc::v1::{
    self, ollama_service_client::OllamaServiceClient, profile_service_client::ProfileServiceClient,
    settings_service_client::SettingsServiceClient,
};

const PAGES: [&str; 5] = [
    "General",
    "Agents",
    "Connections",
    "Folders and search",
    "Stickers",
];

impl Workbench {
    pub(crate) fn settings_can_close(&self, cx: &mut Context<Self>) -> bool {
        let Some(handle) = self.settings else {
            return true;
        };
        handle
            .update(cx, |settings, window, cx| {
                let allowed = settings.allow_close(cx);
                if !allowed {
                    window.activate_window();
                }
                allowed
            })
            .unwrap_or(true)
    }

    pub(crate) fn open_settings(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(window) = self.settings
            && window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let Some(rpc) = self.view.rpc.clone().filter(|_| {
            self.view.mode == Mode::Normal && matches!(self.view.status, State::Connected)
        }) else {
            self.warning = Some("For settings, run qrouton --desktop wails.".into());
            cx.notify();
            return;
        };
        let parent = cx.weak_entity();
        let scale = self.view.scale();
        let bounds = Bounds::centered(None, size(px(920.), px(690.)), cx);
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Settings".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(gpui::point(px(10.), px(18.))),
                }),
                window_decorations: Some(gpui::WindowDecorations::Client),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Settings::new(parent, rpc, scale, window, cx)),
        );
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(handle) => this.settings = Some(handle),
                    Err(e) => this.warning = Some(format!("Couldn’t open Settings. {e}")),
                }
                cx.notify()
            });
        })
        .detach();
    }
}

pub fn input_from(view: &v1::SettingsView) -> v1::SettingsInput {
    v1::SettingsInput {
        orgs: view.orgs.clone(),
        root: view.root.clone(),
        editor: view.editor.clone(),
        launch: view.launch.clone(),
        stickers: view.stickers.clone(),
        chime: view.chime,
        ui_scale: view.ui_scale,
        thoughts: view.thoughts.as_ref().map(|t| v1::ThoughtsInput {
            default_root: t.default_root.clone(),
            roots: t
                .roots
                .iter()
                .cloned()
                .map(|mut row| {
                    row.missing = false;
                    row
                })
                .collect(),
        }),
    }
}

fn merge(
    mut fresh: v1::SettingsInput,
    base: v1::SettingsInput,
    draft: v1::SettingsInput,
) -> Result<v1::SettingsInput, tonic::Status> {
    macro_rules! edit{($($key:ident),*)=>{$(
 if draft.$key!=base.$key{
 if fresh.$key!=base.$key && fresh.$key!=draft.$key{return Err(tonic::Status::aborted(strings::SETTINGS_CONFLICT))}
 fresh.$key=draft.$key;
 }
 )*}}
    edit!(orgs, root, editor, launch, stickers, chime, thoughts);
    Ok(fresh)
}

fn save_error(error: tonic::Status) -> tonic::Status {
    if qrouton_rpc::transient(&error) {
        tonic::Status::new(error.code(), strings::SETTINGS_UNCONFIRMED)
    } else {
        error
    }
}

pub async fn save_changes(
    rpc: Rpc,
    base: &v1::SettingsView,
    draft: &v1::SettingsInput,
) -> Result<(bool, v1::SettingsView), tonic::Status> {
    let original = input_from(base);
    let (input, baseline) = if base.supports_baseline {
        (draft.clone(), Some(original))
    } else {
        let fresh = load(rpc.clone()).await?;
        (merge(input_from(&fresh), original, draft.clone())?, None)
    };
    if !rpc.active() {
        return Err(tonic::Status::unavailable(strings::SETTINGS_OFFLINE));
    }
    let saved = SettingsServiceClient::new(rpc.channel.clone())
        .save(rpc.identity.request(v1::SettingsServiceSaveRequest {
            input: Some(input),
            baseline,
        }))
        .await
        .map_err(save_error)?
        .into_inner();
    Ok((
        saved.result.is_some_and(|r| r.restart_required),
        load(rpc).await.map_err(|error| {
            tonic::Status::new(error.code(), strings::SETTINGS_SAVED_REFRESH_FAILED)
        })?,
    ))
}

struct Shared {
    name: Entity<Input>,
    path: Entity<Input>,
    orgs: Entity<Input>,
}
struct Sticker {
    id: String,
    label: Entity<Input>,
    symbol: Entity<Input>,
    colour: Entity<Input>,
}
struct Form {
    base: v1::SettingsView,
    save_error: Option<String>,
    root: Entity<Input>,
    thoughts: Entity<Input>,
    editor: Entity<Input>,
    launch: Entity<Input>,
    orgs: Entity<Input>,
    chime: bool,
    shared: Vec<Shared>,
    stickers: Vec<Sticker>,
}

impl Form {
    fn new(base: v1::SettingsView, cx: &mut App) -> Self {
        let thoughts = base.thoughts.clone().unwrap_or_default();
        let shared = thoughts
            .roots
            .into_iter()
            .map(|r| Shared::new(r, cx))
            .collect();
        let stickers = base
            .stickers
            .iter()
            .map(|s| Sticker::new(s.clone(), cx))
            .collect();
        Self {
            save_error: None,
            root: text("Sessions folder", base.root.clone(), cx),
            thoughts: text("Use the default folder", thoughts.default_root, cx),
            editor: text("Your $VISUAL or $EDITOR", base.editor.clone(), cx),
            launch: cx.new(|cx| {
                let mut field = Input::new("Runner commands", String::new(), cx).multiline();
                field.set(base.launch.clone(), cx);
                field
            }),
            orgs: text("Org or account name", base.orgs.join(", "), cx),
            chime: base.chime,
            shared,
            stickers,
            base,
        }
    }
    fn saved(
        &mut self,
        result: Result<(bool, v1::SettingsView), String>,
        cx: &mut App,
    ) -> Option<bool> {
        match result {
            Err(error) => {
                self.save_error = Some(error);
                None
            }
            Ok((restart, view)) => {
                *self = Self::new(view, cx);
                Some(restart)
            }
        }
    }

    fn draft(&self, cx: &App) -> v1::SettingsInput {
        let get = |input: &Entity<Input>| input.read(cx).text().to_owned();
        v1::SettingsInput {
            root: get(&self.root),
            orgs: orgs(&get(&self.orgs)),
            editor: get(&self.editor),
            launch: get(&self.launch),
            chime: self.chime,
            ui_scale: self.base.ui_scale,
            thoughts: Some(v1::ThoughtsInput {
                default_root: get(&self.thoughts),
                roots: self
                    .shared
                    .iter()
                    .map(|r| v1::ThoughtsRow {
                        id: get(&r.name),
                        orgs: get(&r.orgs),
                        path: get(&r.path),
                        missing: false,
                    })
                    .collect(),
            }),
            stickers: self
                .stickers
                .iter()
                .map(|s| v1::Sticker {
                    id: s.id.clone(),
                    label: get(&s.label),
                    symbol: get(&s.symbol),
                    colour: get(&s.colour),
                })
                .collect(),
        }
    }
}

impl Shared {
    fn new(row: v1::ThoughtsRow, cx: &mut App) -> Self {
        Self {
            name: text("Name", row.id, cx),
            path: text("Shared folder", row.path, cx),
            orgs: text("Orgs", row.orgs, cx),
        }
    }
}
impl Sticker {
    fn new(row: v1::Sticker, cx: &mut App) -> Self {
        Self {
            id: row.id,
            label: text("Meaning", row.label, cx),
            symbol: text("Symbol", row.symbol, cx),
            colour: text("Colour", row.colour, cx),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pending {
    Load,
    Save,
}

#[derive(Default)]
struct Recovery {
    pending: Option<Pending>,
    reload_required: bool,
    unconfirmed: bool,
}

impl Recovery {
    fn reconnect(&mut self, same_instance: bool, has_form: bool) -> bool {
        self.reload_required |= !same_instance;
        self.unconfirmed |= self.pending.take() == Some(Pending::Save);
        !has_form && !self.reload_required
    }
}

pub struct Settings {
    owner: WeakEntity<Workbench>,
    rpc: Rpc,
    focus: FocusHandle,
    scale: f32,
    page: usize,
    form: Option<Form>,
    placement: Entity<Placement>,
    profiles: Option<v1::ProfilesView>,
    github: Option<v1::GitHubStatus>,
    search: Option<v1::OllamaStatus>,
    recovery: Recovery,
    restart: bool,
    discard: bool,
    message: String,
}

impl Settings {
    fn new(
        owner: WeakEntity<Workbench>,
        rpc: Rpc,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx))
            .detach();
        focus.focus(window, cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| this.allow_close(cx))
                .unwrap_or(true)
        });
        if let Some(main) = owner.upgrade() {
            cx.observe(&main, |this, _, cx| this.sync_connection(cx))
                .detach()
        }
        let placement = cx.new(|cx| Placement::new(rpc.clone(), true, cx));
        let mut this = Self {
            owner,
            rpc,
            focus,
            scale,
            page: 0,
            form: None,
            placement,
            profiles: None,
            github: None,
            search: None,
            recovery: Recovery::default(),
            restart: false,
            discard: false,
            message: String::new(),
        };
        this.reload(cx);
        cx.defer_in(window, |this, _, cx| this.sync_connection(cx));
        this
    }
    fn sync_connection(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let view = &owner.read(cx).view;
        let scale = view.scale();
        let current = view
            .rpc
            .as_ref()
            .filter(|rpc| {
                view.mode == Mode::Normal && matches!(view.status, State::Connected) && rpc.active()
            })
            .cloned();
        if self.scale != scale {
            self.scale = scale;
            cx.notify();
        }
        let Some(rpc) = current else {
            cx.notify();
            return;
        };
        if self.rpc.same_connection(&rpc) {
            return;
        }
        let same_instance = self.rpc.identity.instance == rpc.identity.instance;
        self.rpc = rpc.clone();
        self.github = None;
        self.profiles = None;
        self.search = None;
        self.message.clear();
        if !same_instance {
            self.restart = false;
        }
        let initial_load = self.recovery.reconnect(same_instance, self.form.is_some());
        if !self.recovery.reload_required {
            self.placement.update(cx, |p, cx| p.rebind(rpc.clone(), cx));
            if initial_load {
                self.reload(cx);
            }
            self.page(self.page, cx);
        }
        cx.notify();
    }
    fn writable(&self) -> bool {
        self.rpc.active() && !self.recovery.reload_required
    }
    fn status(&self) -> String {
        if !self.rpc.active() {
            return strings::SETTINGS_OFFLINE.into();
        }
        if self.recovery.reload_required {
            return format!("{} {}", strings::SETTINGS_REPLACED, self.message);
        }
        if self.recovery.unconfirmed {
            return strings::SETTINGS_UNCONFIRMED.into();
        }
        self.form
            .as_ref()
            .and_then(|f| f.save_error.clone())
            .unwrap_or_else(|| self.message.clone())
    }
    pub(crate) fn checking(&self, cx: &App) -> bool {
        self.writable() && self.placement.read(cx).checking
    }
    fn dirty(&self, cx: &App) -> bool {
        self.form
            .as_ref()
            .is_some_and(|f| input_from(&f.base) != f.draft(cx))
    }
    fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.recovery.pending.is_some() && self.rpc.active() && self.form.is_some() {
            return false;
        }
        if self.dirty(cx) {
            self.discard = true;
            cx.notify();
            return false;
        }
        true
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.allow_close(cx) {
            window.remove_window()
        }
    }
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.recovery.pending.is_some() || !self.rpc.active() {
            return;
        }
        self.message.clear();
        if let Some(f) = &mut self.form {
            f.save_error = None;
        }
        self.recovery.pending = Some(Pending::Load);
        request(cx, &self.rpc, load, |this, r, cx| {
            this.recovery.pending = None;
            match r {
                Ok(view) => {
                    this.form = Some(Form::new(view, cx));
                    if this.recovery.reload_required {
                        this.recovery.reload_required = false;
                        this.placement = cx.new(|cx| Placement::new(this.rpc.clone(), true, cx));
                        this.page(this.page, cx);
                    }
                    this.recovery = Recovery::default();
                }
                Err(e) => this.message = e,
            }
        });
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.recovery.pending.is_some() || !self.writable() {
            return;
        }
        let Some(f) = &mut self.form else { return };
        f.save_error = None;
        let base = f.base.clone();
        let draft = f.draft(cx);
        self.recovery.pending = Some(Pending::Save);
        self.recovery.unconfirmed = false;
        self.message = "Saving…".into();
        request(
            cx,
            &self.rpc,
            |rpc| async move { save_changes(rpc, &base, &draft).await },
            |this, r, cx| {
                this.recovery.pending = None;
                if let Some(restart) = this.form.as_mut().and_then(|f| f.saved(r, cx)) {
                    this.restart = restart;
                    this.message = "Saved".into();
                } else {
                    this.message.clear();
                }
            },
        );
        cx.notify()
    }
    fn zoom(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let _ = self
            .owner
            .update(cx, |main, cx| main.dispatch(Action::Zoom(zoom), cx));
    }
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if traverse(e, window, cx) {
            return;
        }
        if e.keystroke.key == "escape" {
            if self.discard {
                self.discard = false;
                cx.notify()
            } else {
                self.close(window, cx)
            }
        } else if let Some(Shortcut::Scale(zoom)) =
            shortcuts::shortcut(&e.keystroke, false, cfg!(target_os = "macos"))
        {
            self.zoom(zoom, cx)
        } else if e.keystroke.key == "f11" {
            window.toggle_fullscreen()
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }
    fn github(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        self.github = None;
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                Ok(SettingsServiceClient::new(rpc.channel)
                    .git_hub_status(
                        rpc.identity
                            .request(v1::SettingsServiceGitHubStatusRequest {}),
                    )
                    .await?
                    .into_inner()
                    .status)
            },
            |this, r, _| match r {
                Ok(status) => this.github = status,
                Err(e) => this.message = e,
            },
        );
    }
    fn profiles(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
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
            |this, r, _| match r {
                Ok(view) => this.profiles = view,
                Err(e) => this.message = e,
            },
        );
    }
    fn search(&mut self, operation: &'static str, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        request(
            cx,
            &self.rpc,
            move |rpc| async move {
                let mut client = OllamaServiceClient::new(rpc.channel);
                let id = rpc.identity;
                match operation {
                    "pull" => {
                        client.pull(id.request(v1::PullRequest {})).await?;
                    }
                    "cancel" => {
                        client
                            .cancel_pull(id.request(v1::CancelPullRequest {}))
                            .await?;
                    }
                    _ => (),
                }
                Ok(client
                    .check(id.request(v1::CheckRequest {}))
                    .await?
                    .into_inner()
                    .status)
            },
            |this, r, cx| match r {
                Ok(status) => {
                    let pulling = status.as_ref().is_some_and(|s| s.state == "pulling");
                    this.search = status;
                    if pulling {
                        let rpc = this.rpc.clone();
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_secs(1))
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                if this.page == 3
                                    && this.rpc.same_connection(&rpc)
                                    && this.rpc.active()
                                    && this.search.as_ref().is_some_and(|s| s.state == "pulling")
                                {
                                    this.search("check", cx)
                                }
                            });
                        })
                        .detach()
                    }
                }
                Err(e) => this.message = e,
            },
        );
    }
    fn open_config(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                SettingsServiceClient::new(rpc.channel)
                    .open_config(
                        rpc.identity
                            .request(v1::SettingsServiceOpenConfigRequest {}),
                    )
                    .await?;
                Ok(())
            },
            |this, r, _| {
                if let Err(e) = r {
                    this.message = e
                }
            },
        );
    }
    fn install_linear(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                SettingsServiceClient::new(rpc.channel)
                    .install_linear(
                        rpc.identity
                            .request(v1::SettingsServiceInstallLinearRequest {}),
                    )
                    .await?;
                Ok(())
            },
            |this, r, _| {
                this.message = r
                    .err()
                    .unwrap_or_else(|| "Installed Linear integration".into())
            },
        );
    }
    fn restart(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                SettingsServiceClient::new(rpc.channel)
                    .relaunch(rpc.identity.request(v1::SettingsServiceRelaunchRequest {}))
                    .await?;
                Ok(())
            },
            |this, r, _| this.message = r.err().unwrap_or_else(|| "Reconnecting…".into()),
        );
    }
    fn page(&mut self, index: usize, cx: &mut Context<Self>) {
        self.page = index;
        match index {
            1 => self.profiles(cx),
            2 => self.github(cx),
            3 => self.search("check", cx),
            _ => (),
        }
        cx.notify()
    }
    fn general(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let scale = (self.scale * 100.).round() as i32;
        let scale_key = |caption: &'static str, zoom: Zoom, enabled: bool| {
            let key = Control::button(format!("zoom-{caption}"), caption, Button::Neutral);
            if enabled {
                key.on_activate(cx.listener(move |this, _, _, cx| this.zoom(zoom, cx)))
            } else {
                key.disabled()
            }
        };
        section("Files")
            .child(
                setting(
                    "Open files in",
                    "Include {path} in your command and optionally {line}.",
                )
                .child(f.editor.clone()),
            )
            .child(group("Display"))
            .child(
                setting(
                    "Interface size",
                    "Zoom changes this window and its workbench.",
                )
                .child(scale_key(
                    "−",
                    Zoom::Out,
                    f.base.ui_scale_steps.iter().any(|&v| v < scale),
                ))
                .child(format!("{scale}%"))
                .child(scale_key(
                    "+",
                    Zoom::In,
                    f.base.ui_scale_steps.iter().any(|&v| v > scale),
                )),
            )
            .child(group("Sound"))
            .child(
                setting(
                    "Chime when an agent is waiting for you",
                    "Stays quiet for the session you’re looking at.",
                )
                .child(
                    Control::button("chime", if f.chime { "On" } else { "Off" }, Button::Neutral)
                        .selected(f.chime)
                        .on_activate(cx.listener(|this, _, _, cx| {
                            if let Some(f) = &mut this.form {
                                f.chime = !f.chime;
                                cx.notify()
                            }
                        })),
                ),
            )
    }
    fn agents(&self, f: &Form) -> Div {
        let mut body=section("Profiles").child(small().child("Choose a profile at session start or from its session menu. To manage accounts, run qrouton --desktop wails."));
        if let Some(profiles) = &self.profiles {
            for runner in &profiles.runners {
                body = body.child(group(&runner.label));
                for profile in &runner.profiles {
                    body = body.child(
                        setting(&profile.label, &profile.dir)
                            .child(format!("{} sessions", profile.sessions)),
                    )
                }
            }
        }
        body.child(group("Start commands"))
            .child(
                small().child(
                    "JSON overrides for new agents. Leave empty to use the built-in commands.",
                ),
            )
            .child(row().child(f.launch.clone()))
    }
    fn connections(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let label = match self.github.as_ref() {
            Some(status) if !status.login.is_empty() => format!("Signed in as {}", status.login),
            Some(status) if !status.check.is_empty() => format!("GitHub · {}", status.check),
            Some(_) => "Sign in from a terminal with gh auth login".to_owned(),
            None => "Checking GitHub…".to_owned(),
        };
        let mut d = section("GitHub")
            .child(
                setting(&label, "").child(
                    Control::button("github", "Check again", Button::Neutral)
                        .on_activate(cx.listener(|this, _, _, cx| this.github(cx))),
                ),
            )
            .child(
                setting(
                    "Show repositories from",
                    "Separate organisations and accounts with commas.",
                )
                .child(f.orgs.clone()),
            )
            .when(f.base.pinned.as_ref().is_some_and(|p| p.orgs), |d| {
                d.child(small().child("An environment variable overrides these accounts."))
            });
        if let Some(linear) = &f.base.linear {
            let snippet = linear.snippet.clone();
            d = d
                .child(group("Linear"))
                .child(
                    setting("Start a session from an issue", &linear.path)
                        .child(
                            Control::button("copy-linear", "Copy config", Button::Neutral)
                                .on_activate(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        snippet.clone(),
                                    ))
                                }),
                        )
                        .child(
                            Control::button(
                                "linear",
                                if linear.replaces {
                                    "Replace entry"
                                } else {
                                    "Install"
                                },
                                Button::Neutral,
                            )
                            .on_activate(cx.listener(|this, _, _, cx| this.install_linear(cx))),
                        ),
                )
                .when(!linear.error.is_empty(), |d| {
                    d.child(small().child(linear.error.clone()))
                });
        }
        d
    }
    fn folders(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let mut d=section("Sessions")
 .child(small().child(if f.base.pinned.as_ref().is_some_and(|p|p.root){"An environment variable overrides the sessions folder."}else{"Changing this folder takes effect after a restart."}))
 .child(folder(&f.root)).child(group("Thoughts folder"))
 .child(small().child("A session using only repositories from these organisations saves its documents in the shared folder."));
        for (i, r) in f.shared.iter().enumerate() {
            d = d.child(
                column()
                    .bg(rgb(SHELL))
                    .p(units(12.))
                    .gap(units(8.))
                    .child(
                        row().child(r.name.clone()).child(r.orgs.clone()).child(
                            Control::button(("remove-folder", i), "Remove", Button::Neutral)
                                .on_activate(cx.listener(move |this, _, _, cx| {
                                    if let Some(f) = &mut this.form
                                        && i < f.shared.len()
                                    {
                                        f.shared.remove(i);
                                        cx.notify()
                                    }
                                })),
                        ),
                    )
                    .child(folder(&r.path)),
            )
        }
        d = d
            .child(row().child(
                Control::button("add-shared", "Add shared folder", Button::Neutral).on_activate(
                    cx.listener(|this, _, _, cx| {
                        if let Some(f) = &mut this.form {
                            f.shared.push(Shared::new(Default::default(), cx));
                            cx.notify()
                        }
                    }),
                ),
            ))
            .child("Default thoughts folder")
            .child(folder(&f.thoughts));
        if !self.restart && self.writable() {
            d = d.child(self.placement.clone())
        }
        d = d.child(group("Search")).child(
            small().child("Use Ollama to search past research, specs and plans by meaning."),
        );
        if let Some(status) = &self.search {
            let mut line = setting(
                &status.model,
                &format!("{} {}", status.state, status.detail),
            );
            let (action, label) = match status.state.as_str() {
                "pulling" => ("cancel", "Cancel"),
                "missing" | "failed" => ("pull", "Download"),
                _ => ("check", "Check again"),
            };
            line = line.child(
                Control::button("search-model", label, Button::Neutral)
                    .on_activate(cx.listener(move |this, _, _, cx| this.search(action, cx))),
            );
            d = d.child(line)
        }
        d
    }
    fn stickers(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let mut d=section("Session marks").child(small().child("Click the sticker on a session to cycle through these in order. Removing one also removes it from sessions."))
 .child(row().child(div().flex_1().child("Meaning")).child(div().flex_1().child("Colour")).child(div().flex_1().child("Symbol")));
        for (i, s) in f.stickers.iter().enumerate() {
            d = d.child(
                row()
                    .child(s.label.clone())
                    .child(s.colour.clone())
                    .child(s.symbol.clone())
                    .child(
                        Control::button(("remove-sticker", i), "Remove", Button::Neutral)
                            .on_activate(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = &mut this.form
                                    && i < f.stickers.len()
                                {
                                    f.stickers.remove(i);
                                    cx.notify()
                                }
                            })),
                    ),
            )
        }
        d.child(row().child(
            Control::button("add-sticker", "Add sticker", Button::Neutral).on_activate(
                cx.listener(|this, _, _, cx| {
                    if let Some(f) = &mut this.form {
                        f.stickers.push(Sticker::new(Default::default(), cx));
                        cx.notify()
                    }
                }),
            ),
        ))
    }
}

fn section(label: &str) -> Div {
    column()
        .flex_none()
        .gap(units(10.))
        .child(heading(SESSION).child(label.to_owned()))
}
fn group(label: &str) -> Div {
    heading(SESSION).mt(units(18.)).child(label.to_owned())
}
fn setting(name: &str, detail: &str) -> Div {
    row()
        .flex_none()
        .p(units(12.))
        .gap(units(10.))
        .bg(rgb(SHELL))
        .rounded(units(RADIUS))
        .child(
            column()
                .flex_1()
                .child(name.to_owned())
                .when(!detail.is_empty(), |d| {
                    d.child(small().child(detail.to_owned()))
                }),
        )
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        set_scale(window, self.scale);
        let mut nav = column()
            .flex_none()
            .w(units(192.))
            .p(units(12.))
            .gap(units(5.))
            .child(frame::header(
                row()
                    .h(units(36.))
                    .when(!cfg!(target_os = "macos"), |d| d.child("Settings")),
            ));
        for (i, name) in PAGES.into_iter().enumerate() {
            let current = i == self.page;
            nav = nav.child(
                div()
                    .rounded(units(RADIUS))
                    .when(current, |d| {
                        d.bg(rgb(SESSION_SELECTED))
                            .border_b(units(5.))
                            .border_color(rgb(BLUE))
                    })
                    .child(
                        Control::link(
                            ("settings", i),
                            name.to_owned(),
                            name.to_owned(),
                            None,
                            None,
                        )
                        .selected(current)
                        .on_activate(cx.listener(move |this, _, _, cx| this.page(i, cx))),
                    ),
            );
        }
        nav = nav.child(div().flex_1()).child(
            Control::link(
                "open-config",
                "Open config.json".into(),
                "Open config.json".into(),
                None,
                None,
            )
            .on_activate(cx.listener(|this, _, _, cx| this.open_config(cx))),
        );
        let mut content = column()
            .flex_1()
            .rounded(units(RADIUS))
            .my(units(8.))
            .mr(units(8.))
            .bg(rgb(PANEL))
            .border_b(units(6.))
            .border_color(rgb(MENU))
            .child(frame::header(
                row()
                    .flex_none()
                    .h(units(74.))
                    .px(units(24.))
                    .child(title().flex_1().child(PAGES[self.page]))
                    .child(
                        Control::button("close-settings", "Close", Button::Neutral)
                            .on_activate(cx.listener(|this, _, w, cx| this.close(w, cx))),
                    ),
            ));
        if self.discard {
            content = content.child(
                column()
                    .px(units(24.))
                    .gap(units(12.))
                    .child("Discard unsaved settings?")
                    .child(
                        row()
                            .child(
                                Control::button("keep-editing", "Keep editing", Button::Neutral)
                                    .on_activate(cx.listener(|this, _, _, cx| {
                                        this.discard = false;
                                        cx.notify()
                                    })),
                            )
                            .child(
                                Control::button("discard-settings", "Discard", Button::Danger)
                                    .on_activate(
                                        cx.listener(|_, _, window, _| window.remove_window()),
                                    ),
                            ),
                    ),
            );
        } else if (self.recovery.pending.is_none() || !self.rpc.active())
            && let Some(f) = &self.form
        {
            let body = match self.page {
                0 => self.general(f, cx),
                1 => self.agents(f),
                2 => self.connections(f, cx),
                3 => self.folders(f, cx),
                _ => self.stickers(f, cx),
            };
            content = content.child(
                column()
                    .flex_1()
                    .id(("settings-page", self.page))
                    .overflow_y_scroll()
                    .px(units(32.))
                    .py(units(12.))
                    .child(body),
            );
        }
        if !self.discard {
            if self.restart && self.writable() {
                content = content.child(
                    setting(
                        "Restart to use the new folders",
                        "Finish or unload running agents and shells first.",
                    )
                    .child(
                        Control::button("restart", "Restart", Button::Neutral)
                            .on_activate(cx.listener(|this, _, _, cx| this.restart(cx))),
                    ),
                )
            }
            content = content.child(
                row()
                    .flex_none()
                    .p(units(18.))
                    .child(small().flex_1().child(self.status()))
                    .when(self.recovery.pending.is_none() && self.rpc.active(), |d| {
                        d.child(
                            Control::button(
                                "settings-reload",
                                "Discard and reload",
                                Button::Neutral,
                            )
                            .on_activate(cx.listener(|this, _, _, cx| this.reload(cx))),
                        )
                        .when(
                            self.form.is_some() && self.writable(),
                            |d| {
                                d.child(
                                    Control::button(
                                        "settings-save",
                                        "Save changes",
                                        Button::Strong,
                                    )
                                    .on_activate(cx.listener(|this, _, _, cx| this.save(cx))),
                                )
                            },
                        )
                    }),
            );
        }
        interface(row())
            .gap_0()
            .size_full()
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .id("settings-window")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &platform::CloseWindow, w, cx| this.close(w, cx)))
            .on_action(cx.listener(|this, _: &platform::ZoomIn, _, cx| this.zoom(Zoom::In, cx)))
            .on_action(cx.listener(|this, _: &platform::ZoomOut, _, cx| this.zoom(Zoom::Out, cx)))
            .on_action(
                cx.listener(|this, _: &platform::ActualSize, _, cx| this.zoom(Zoom::Reset, cx)),
            )
            .on_action(|_: &platform::FullScreen, w, _| w.toggle_fullscreen())
            .on_action(|_: &platform::Minimize, w, _| w.minimize_window())
            .on_action(|_: &platform::Maximize, w, _| w.zoom_window())
            .child(nav.h_full())
            .child(content.h_full())
            .children(frame::Frame::read(window, cx).edges())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_save_transport_failure_warns_about_unknown_outcome_but_conflicts_keep_their_reason()
    {
        let lost = save_error(tonic::Status::unavailable("lost"));
        assert_eq!(lost.message(), strings::SETTINGS_UNCONFIRMED);
        let conflict = save_error(tonic::Status::aborted("editor changed"));
        assert_eq!(conflict.message(), "editor changed");
    }

    #[test]
    fn reconnect_resumes_initial_settings_load_without_replaying_a_save() {
        let mut recovery = Recovery {
            pending: Some(Pending::Load),
            ..Default::default()
        };
        assert!(recovery.reconnect(true, false));
        assert_eq!(recovery.pending, None);
        recovery.pending = Some(Pending::Save);
        assert!(!recovery.reconnect(true, true));
        assert_eq!(recovery.pending, None);
        assert!(recovery.unconfirmed);
        assert!(!recovery.reload_required);
        assert!(!recovery.reconnect(false, true));
        assert!(recovery.reload_required);
        assert!(!recovery.reconnect(true, true));
        assert!(recovery.reload_required);
    }

    #[gpui::test]
    fn conflicting_save_keeps_the_edited_field_and_original_until_reload(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let mut form = Form::new(
                v1::SettingsView {
                    editor: "vim".into(),
                    ..Default::default()
                },
                cx,
            );
            form.editor
                .update(cx, |field, cx| field.set("zed".into(), cx));
            assert_eq!(form.saved(Err("Reload Settings".into()), cx), None);
            assert_eq!(form.draft(cx).editor, "zed");
            assert_eq!(form.base.editor, "vim");
            assert_eq!(form.save_error.as_deref(), Some("Reload Settings"));
            let latest = v1::SettingsView {
                editor: "code".into(),
                ..Default::default()
            };
            form = Form::new(latest, cx);
            assert_eq!(form.draft(cx).editor, "code");
            assert!(form.save_error.is_none());
        });
    }

    #[test]
    fn changing_chime_keeps_another_windows_zoom_and_folders() {
        let base = v1::SettingsInput {
            chime: true,
            ..Default::default()
        };
        let mut fresh = base.clone();
        fresh.ui_scale = 130;
        fresh.root = "~/projects".into();
        let mut draft = base.clone();
        draft.chime = false;
        let merged = merge(fresh.clone(), base, draft).unwrap();
        fresh.chime = false;
        assert_eq!(merged, fresh);
    }
    #[test]
    fn a_second_window_cannot_overwrite_a_concurrent_editor_change() {
        let base = v1::SettingsInput::default();
        let mut fresh = base.clone();
        fresh.editor = "zed {path}".into();
        let mut draft = base.clone();
        draft.editor = "code {path}".into();
        assert!(merge(fresh, base, draft).is_err());
    }
}
