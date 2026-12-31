use crate::{
    commands::Shortcut,
    frame,
    machine::Machine,
    machines::{Attempt, Desk, Prompt},
    platform,
    session::{Action, Mode, Rpc, State, Zoom},
    setup::{Input, Placement, load, request, traverse},
    shortcuts, strings,
    theme::*,
    ui::{self, Button, Control},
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

fn text(label: &'static str, value: String, cx: &mut App) -> Entity<Input> {
    cx.new(|cx| Input::setting(label, value, cx))
}
mod agents;
mod connections;
mod folders;
mod general;
mod layout;
mod machines;
mod profiles;
mod search;
mod stickers;

use agents::Commands;
pub(crate) use layout::Page;
use layout::*;
use strings::prefs::*;

impl Workbench {
    /// Whether Settings has nothing unsaved. If it is in the way of a swap, it carries
    /// that on once the user agrees to lose the edits.
    pub(crate) fn settings_can_close(&self, swap: Option<u64>, cx: &mut Context<Self>) -> bool {
        let Some(handle) = self.settings else {
            return true;
        };
        handle
            .update(cx, |settings, window, cx| {
                let allowed = settings.allow_leave(swap, cx);
                if !allowed {
                    window.activate_window();
                }
                allowed
            })
            // A window that is only busy may have edits, so it is not one that has gone.
            .unwrap_or_else(|_| {
                let id = gpui::AnyWindowHandle::from(handle).window_id();
                !cx.windows().iter().any(|window| window.window_id() == id)
            })
    }

    pub(crate) fn open_settings(
        &mut self,
        page: Option<Page>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connected = matches!(self.view.status, State::Connected);
        if let Some(settings) = self.settings
            && settings
                .update(cx, |settings, window, cx| {
                    if let Some(page) = page {
                        settings.page(page, cx);
                    }
                    window.activate_window()
                })
                .is_ok()
        {
            return;
        }
        let page = if connected {
            page.unwrap_or(Page::General)
        } else {
            Page::Machines
        };
        let rpc = self.view.rpc.clone().filter(|_| connected);
        let Some(rpc) = rpc
            .or_else(|| self.swapping.news.idle.clone())
            .filter(|_| self.view.mode == Mode::Normal)
        else {
            self.warning = Some(strings::SETTINGS_CLOSED.into());
            cx.notify();
            return;
        };
        let parent = cx.weak_entity();
        let main = window.window_handle();
        let desk = self.commands.machines.clone();
        let scale = self.view.scale();
        let bounds = Bounds::centered(None, size(px(920.), px(690.)), cx);
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(strings::SETTINGS.into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(gpui::point(px(10.), px(18.))),
                }),
                window_decorations: Some(gpui::WindowDecorations::Client),
                app_id: Some(strings::APP_ID.into()),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| Settings::new(parent, main, rpc, desk, page, scale, window, cx))
            },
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
    missing_path: Option<String>,
    editing: bool,
    name: Entity<Input>,
    path: Entity<Input>,
    orgs: Entity<Input>,
}
struct Sticker {
    id: String,
    label: Entity<Input>,
    symbol: String,
    colour: String,
}
/// All that can be lost with this window, as typed, since a draft leaves out what is bad
/// or not added yet.
#[derive(PartialEq)]
struct Edits {
    form: Option<(v1::SettingsInput, Vec<String>)>,
    profile: Option<profiles::Typed>,
}

struct Form {
    base: v1::SettingsView,
    save_error: Option<String>,
    root: Entity<Input>,
    thoughts: Entity<Input>,
    editor: Entity<Input>,
    commands: Commands,
    editor_explicit: bool,
    new_owner: Entity<Input>,
    owners: Vec<String>,
    selected: usize,
    expanded: Option<usize>,
    config: bool,
    chime: bool,
    shared: Vec<Shared>,
    stickers: Vec<Sticker>,
}

impl Form {
    fn new(mut base: v1::SettingsView, cx: &mut App) -> Self {
        // Runner legends may repeat the provider for each named profile.
        let mut seen = std::collections::HashSet::new();
        base.runners.retain(|r| seen.insert(r.id.clone()));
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
            root: text(strings::SESSIONS_FOLDER, base.root.clone(), cx),
            thoughts: text(strings::USE_DEFAULT_FOLDER, thoughts.default_root, cx),
            editor: text(COMMAND, base.editor.clone(), cx),
            editor_explicit: !base.editor.is_empty(),
            commands: Commands::new(&base, cx),
            owners: base.orgs.clone(),
            new_owner: text(strings::ORG_NAME, String::new(), cx),
            selected: 0,
            expanded: Some(0),
            config: false,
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

    fn edits(&self, cx: &App) -> (v1::SettingsInput, Vec<String>) {
        let typed = self.commands.fields.iter().map(|(_, field)| field);
        let typed = typed.chain([&self.commands.raw, &self.new_owner]);
        (
            self.draft(cx),
            typed
                .map(|field| field.read(cx).text().to_owned())
                .collect(),
        )
    }

    fn draft(&self, cx: &App) -> v1::SettingsInput {
        let get = |input: &Entity<Input>| input.read(cx).text().to_owned();
        v1::SettingsInput {
            root: get(&self.root),
            orgs: self.owners.clone(),
            editor: get(&self.editor),
            launch: self.commands.value(cx).unwrap_or_default(),
            chime: self.chime,
            ui_scale: self.base.ui_scale,
            thoughts: (self.base.thoughts.is_some()
                || !self.shared.is_empty()
                || !get(&self.thoughts).is_empty())
            .then(|| v1::ThoughtsInput {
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
                    symbol: s.symbol.clone(),
                    colour: s.colour.clone(),
                })
                .collect(),
        }
    }
}

impl Shared {
    fn new(row: v1::ThoughtsRow, cx: &mut App) -> Self {
        Self {
            missing_path: row.missing.then(|| row.path.clone()),
            editing: row.id.is_empty(),
            name: text(NAME, row.id, cx),
            path: text(SHARED, row.path, cx),
            orgs: text(ORGS, row.orgs, cx),
        }
    }
}
impl Sticker {
    fn new(row: v1::Sticker, cx: &mut App) -> Self {
        Self {
            id: row.id,
            label: text(strings::MEANING, row.label, cx),
            symbol: row.symbol,
            colour: row.colour,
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
    main: gpui::AnyWindowHandle,
    rpc: Rpc,
    focus: FocusHandle,
    scale: f32,
    pub(crate) page: Page,
    probe: u64,
    download: search::Download,
    statuses: Option<Vec<v1::ProfileStatus>>,
    profile_error: Option<String>,
    accounts: profiles::Accounts,
    github_error: Option<String>,
    search_error: Option<String>,
    installing: bool,
    linear_result: Option<Result<(), String>>,
    editing_root: bool,
    editing_default: bool,
    picker: bool,
    editor_menu: bool,
    menu_focus: ui::MenuFocus,
    menu_origin: Option<FocusHandle>,
    menu_scroll: gpui::ScrollHandle,
    stacked: bool,
    copied: Option<(&'static str, std::time::Instant)>,
    scroll: [gpui::ScrollHandle; 6],
    form: Option<Form>,
    placement: Entity<Placement>,
    profiles: Option<v1::ProfilesView>,
    github: Option<v1::GitHubStatus>,
    search: Option<v1::OllamaStatus>,
    recovery: Recovery,
    restart: bool,
    /// Whether the main window has a new session half made, copied for drawing.
    drafting: bool,
    discard: bool,
    /// The swap to carry on with if the edits are discarded. Without one, the question
    /// is about closing this window.
    swap: Option<u64>,
    /// The edits that the user has agreed to lose, and the swap they agreed to.
    forgone: Option<(u64, Edits)>,
    another: Entity<Input>,
    /// Copied from the main window, which a draw must not read. GPUI would then take
    /// this window for the main one's.
    machines: crate::machines::News,
    desk: Desk,
    attempt: Option<Attempt>,
    /// The key that answers for the attempt, which has the keyboard as it goes on.
    next: FocusHandle,
    was_busy: Option<bool>,
    pub(crate) prompt: Option<Prompt>,
    origin: Option<FocusHandle>,
    keep: FocusHandle,
    message: String,
}

impl Settings {
    fn new(
        owner: WeakEntity<Workbench>,
        main: gpui::AnyWindowHandle,
        rpc: Rpc,
        desk: Desk,
        page: Page,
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
            main,
            rpc,
            focus,
            scale,
            page,
            probe: 0,
            download: Default::default(),
            statuses: None,
            profile_error: None,
            accounts: Default::default(),
            github_error: None,
            search_error: None,
            installing: false,
            linear_result: None,
            editing_root: false,
            editing_default: false,
            picker: false,
            editor_menu: false,
            menu_focus: Default::default(),
            menu_origin: None,
            menu_scroll: Default::default(),
            stacked: false,
            copied: None,
            scroll: Default::default(),
            form: None,
            placement,
            profiles: None,
            github: None,
            search: None,
            recovery: Recovery::default(),
            restart: false,
            drafting: false,
            discard: false,
            swap: None,
            forgone: None,
            another: text(strings::machines::EXAMPLE, String::new(), cx),
            machines: Default::default(),
            desk,
            attempt: None,
            next: cx.focus_handle().tab_stop(true),
            was_busy: None,
            prompt: None,
            origin: None,
            keep: cx.focus_handle().tab_stop(true),
            message: String::new(),
        };
        this.reload(cx);
        observe(&this.another, &this.scroll[Page::Machines as usize], cx);
        cx.on_release(|this, cx| this.stop_picking(cx)).detach();
        cx.defer_in(window, |this, _, cx| {
            this.sync_connection(cx);
            this.page(this.page, cx)
        });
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
        self.sync_machines(cx);
        let drafting = self.draft_open(cx);
        if self.drafting != drafting {
            self.drafting = drafting;
            cx.notify();
        }
        self.observe_accounts(&owner, current.as_ref(), cx);
        let Some(rpc) = current else {
            if self.alone() && self.page != Page::Machines {
                self.page(Page::Machines, cx);
            }
            cx.notify();
            return;
        };
        if self.rpc.same_connection(&rpc) {
            return;
        }
        let same_instance =
            self.rpc.is_idle() || self.rpc.identity.instance == rpc.identity.instance;
        self.accounts.reconnect(same_instance);
        self.rpc = rpc.clone();
        self.installing = false;
        self.linear_result = None;
        self.github_error = None;
        self.profile_error = None;
        self.search_error = None;
        self.statuses = None;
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
    /// Whether signing in or restarting would harm a new session in the main window.
    fn draft_open(&self, cx: &App) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).assembly.drafting(cx))
    }
    /// Whether the daemon's files are on this computer.
    fn here(&self) -> bool {
        self.rpc.machine.here().is_some()
    }
    /// Whether there is nothing to set, because no daemon has been reached.
    fn alone(&self) -> bool {
        self.form.is_none() && !self.rpc.active()
    }
    fn writable(&self) -> bool {
        self.rpc.active() && !self.recovery.reload_required
    }
    fn status(&self) -> String {
        let connection = if self.alone() {
            ""
        } else if !self.rpc.active() {
            strings::SETTINGS_OFFLINE
        } else if self.recovery.reload_required {
            strings::SETTINGS_REPLACED
        } else if self.recovery.unconfirmed {
            strings::SETTINGS_UNCONFIRMED
        } else {
            ""
        };
        [
            connection,
            self.form
                .as_ref()
                .and_then(|f| f.save_error.as_deref())
                .unwrap_or_default(),
            if self.rpc.active() { &self.message } else { "" },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
    }
    fn observe_fields(&self, cx: &mut Context<Self>) {
        let Some(f) = &self.form else { return };
        let watch =
            |field, page, cx: &mut Context<Self>| observe(field, &self.scroll[page as usize], cx);
        watch(&f.editor, Page::General, cx);
        watch(&f.new_owner, Page::Connections, cx);
        watch(&f.commands.raw, Page::Agents, cx);
        for (_, field) in &f.commands.fields {
            watch(field, Page::Agents, cx)
        }
        for field in [&f.root, &f.thoughts]
            .into_iter()
            .chain(f.shared.iter().flat_map(|r| [&r.name, &r.orgs, &r.path]))
        {
            watch(field, Page::Folders, cx)
        }
        for sticker in &f.stickers {
            watch(&sticker.label, Page::Stickers, cx)
        }
    }
    pub(crate) fn checking(&self, cx: &App) -> bool {
        self.writable() && self.placement.read(cx).checking
    }
    /// Whether the form has something to save.
    fn dirty(&self, cx: &App) -> bool {
        self.form
            .as_ref()
            .is_some_and(|f| f.commands.value(cx).is_err() || input_from(&f.base) != f.draft(cx))
    }
    /// Whether closing this window loses something, which its Save may know nothing of.
    fn unsaved(&self, cx: &App) -> bool {
        let owner = self.form.as_ref().map(|f| f.new_owner.read(cx).text());
        self.dirty(cx)
            || owner.is_some_and(|owner| !owner.trim().is_empty())
            || self.accounts.typed(cx).is_some()
    }
    fn edits(&self, cx: &App) -> Edits {
        Edits {
            form: self.form.as_ref().map(|form| form.edits(cx)),
            profile: self.accounts.typed(cx),
        }
    }
    fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.allow_leave(None, cx)
    }
    pub(crate) fn asks_to_discard(&self, swap: u64) -> bool {
        self.discard && self.swap == Some(swap)
    }
    fn allow_leave(&mut self, swap: Option<u64>, cx: &mut Context<Self>) -> bool {
        if swap.is_none() {
            // Any question is now about closing, so the swap no longer has an answer.
            // Whoever then keeps the edits no longer agrees to lose them.
            self.end_asking(cx);
            self.forgone = None;
        } else if self.discard && self.swap != swap {
            // The answer would be about closing this window, not about the swap.
            self.message = strings::machines::STOPPED_ASKING.into();
            cx.notify();
            return false;
        }
        if (self.accounts.saving || self.recovery.pending.is_some())
            && self.rpc.active()
            && self.form.is_some()
        {
            if swap.is_some() {
                self.message = strings::machines::SAVING.into();
                cx.notify();
            }
            return false;
        }
        let forgone = self.forgone.as_ref().filter(|(id, _)| swap == Some(*id));
        let agreed = forgone.is_some_and(|(_, edits)| *edits == self.edits(cx));
        if self.unsaved(cx) && !agreed {
            self.discard = true;
            self.swap = swap;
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
        if self.accounts.saving
            || self.installing
            || self.recovery.pending.is_some()
            || !self.rpc.active()
        {
            return;
        }
        self.message.clear();

        self.recovery.pending = Some(Pending::Load);
        cx.notify();
        request(cx, &self.rpc, load, |this, r, cx| {
            this.recovery.pending = None;
            match r {
                Ok(view) => {
                    this.form = Some(Form::new(view, cx));
                    this.observe_fields(cx);
                    this.linear_result = None;
                    if this.recovery.reload_required {
                        this.recovery.reload_required = false;
                        this.placement = cx.new(|cx| Placement::new(this.rpc.clone(), true, cx));
                    }
                    this.recovery = Recovery::default();
                    this.page(this.page, cx);
                }
                Err(e) => this.message = e,
            }
        });
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.accounts.saving
            || self.installing
            || self.recovery.pending.is_some()
            || !self.writable()
        {
            return;
        }
        let Some(f) = &mut self.form else { return };
        if f.invalid(cx) {
            return;
        }
        f.save_error = None;
        let base = f.base.clone();
        let draft = f.draft(cx);
        self.recovery.pending = Some(Pending::Save);
        self.recovery.unconfirmed = false;
        self.message = SAVING.into();
        request(
            cx,
            &self.rpc,
            |rpc| async move { save_changes(rpc, &base, &draft).await },
            |this, r, cx| {
                this.recovery.pending = None;
                if let Some(restart) = this.form.as_mut().and_then(|f| f.saved(r, cx)) {
                    this.observe_fields(cx);
                    this.accounts.next_probe();
                    this.profiles = None;
                    this.statuses = None;
                    if this.page == Page::Agents {
                        this.profiles(cx)
                    }
                    this.restart = restart;
                    this.message = strings::SAVED.into();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(1600))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if this.message == strings::SAVED {
                                this.message.clear();
                                cx.notify()
                            }
                        });
                    })
                    .detach();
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
    fn keep_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.discard = false;
        self.end_asking(cx);
        if let Some(origin) = self.origin.take() {
            origin.focus(window, cx);
        }
        cx.notify();
    }
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if (self.picker || self.editor_menu || self.profile_menu_open()) && !self.discard {
            if matches!(e.keystroke.key.as_str(), "escape" | "tab") {
                self.dismiss_menu(window, cx);
            } else if !self.menu_focus.navigate(&e.keystroke, window, cx) {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if traverse(e, window, cx) {
            return;
        }
        if !self.discard
            && self.page == Page::Agents
            && !self.picker
            && self.profile_key(&e.keystroke.key, window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if e.keystroke.key == "enter"
            && !self.discard
            && self
                .form
                .as_ref()
                .is_some_and(|f| f.new_owner.read(cx).focus.is_focused(window))
        {
            self.add_owner(cx)
        } else if e.keystroke.key == "enter"
            && !e.is_held
            && !self.discard
            && self.enter_machine(window, cx)
        {
        } else if e.keystroke.key == "escape" {
            if self.discard {
                self.keep_editing(window, cx)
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
    fn dismiss_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.picker = false;
        self.editor_menu = false;
        if self.profile_menu_open() {
            self.dismiss(false, cx);
        }
        if let Some(origin) = self.menu_origin.take() {
            origin.focus(w, cx);
        }
        cx.notify();
    }
    fn open_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu_origin = w.focused(cx);
        self.menu_scroll = Default::default();
        self.menu_focus.clear();
        self.menu_focus.enter(w, cx);
        cx.notify();
    }
    fn choices(
        &self,
        key: ui::MenuKey,
        width: f32,
        items: Div,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let scroll = self.menu_scroll.clone();
        let owner = cx.weak_entity();
        ui::floating_menu(
            "settings-menu",
            ui::Placement::Below(key),
            width,
            move |panel| {
                panel
                    .track_scroll(&scroll)
                    .overflow_y_scroll()
                    .child(items.flex_none())
            },
            move |w, cx| {
                let _ = owner.update(cx, |this, cx| this.dismiss_menu(w, cx));
            },
        )
    }

    fn github(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let ticket = self.next_probe();
        self.github_error = None;
        self.github = None;
        cx.notify();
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
            move |this, r, _| {
                if this.current(ticket) {
                    match r {
                        Ok(Some(status)) => this.github = Some(status),
                        Ok(None) => this.github_error = Some(strings::UNAVAILABLE.into()),
                        Err(e) => this.github_error = Some(e),
                    }
                }
            },
        );
    }
    fn search(&mut self, operation: &'static str, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let ticket = self.next_probe();
        self.search_error = None;
        if operation != "check" {
            self.download = Default::default()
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
            move |this, r, cx| {
                if this.current(ticket) {
                    match r {
                        Ok(None) => this.search_error = Some(strings::UNAVAILABLE.into()),
                        Ok(Some(status)) => {
                            let pulling = status.state == "pulling";
                            if pulling && operation == "check" {
                                this.download.accept(&status.state);
                            }
                            this.set_model(Some(status));
                            if pulling {
                                let rpc = this.rpc.clone();
                                cx.spawn(async move |this, cx| {
                                    cx.background_executor()
                                        .timer(std::time::Duration::from_secs(1))
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        if this.current(ticket)
                                            && this.page == Page::Folders
                                            && this.rpc.same_connection(&rpc)
                                            && this.rpc.active()
                                            && this
                                                .search
                                                .as_ref()
                                                .is_some_and(|s| s.state == "pulling")
                                        {
                                            this.search("check", cx)
                                        }
                                    });
                                })
                                .detach()
                            }
                        }
                        Err(e) => this.search_error = Some(e),
                    }
                }
            },
        );
    }
    fn open_config(&mut self, cx: &mut Context<Self>) {
        if !self.here() || !self.writable() {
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
        if !self.here() || !self.writable() || self.installing || self.recovery.pending.is_some() {
            return;
        }
        self.installing = true;
        self.linear_result = None;
        cx.notify();
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                Ok(SettingsServiceClient::new(rpc.channel)
                    .install_linear(
                        rpc.identity
                            .request(v1::SettingsServiceInstallLinearRequest {}),
                    )
                    .await?
                    .into_inner()
                    .linear)
            },
            |this, r, _| {
                this.installing = false;
                this.linear_result = Some(r.and_then(|linear| {
                    let linear = linear.ok_or_else(|| strings::UNAVAILABLE.to_string())?;
                    if let Some(f) = &mut this.form {
                        f.base.linear = Some(linear);
                    }
                    Ok(())
                }));
            },
        );
    }
    fn restart(&mut self, cx: &mut Context<Self>) {
        if !self.writable() || self.draft_open(cx) {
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
    fn next_probe(&mut self) -> u64 {
        self.probe += 1;
        self.probe
    }
    fn current(&self, ticket: u64) -> bool {
        self.probe == ticket && self.writable()
    }
    fn page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.next_probe();
        self.download = Default::default();
        self.page = page;
        self.picker = false;
        self.editor_menu = false;
        match page {
            Page::Agents => self.profiles(cx),
            Page::Connections => self.github(cx),
            Page::Folders => self.search("check", cx),
            Page::Machines => self.desk.list(None),
            _ => (),
        }
        cx.notify()
    }
}
#[cfg(test)]
impl Settings {
    pub(crate) fn sample(
        owner: WeakEntity<Workbench>,
        rpc: Rpc,
        page: usize,
        scale: f32,
        view: v1::SettingsView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let main = window.window_handle();
        let (desk, _) = crate::machines::desk();
        let mut this = Self::new(owner, main, rpc, desk, PAGES[page], scale, window, cx);
        this.recovery = Recovery::default();
        this.form = Some(Form::new(view, cx));
        this
    }

    /// The first agent open, and Linear just installed with its config on show.
    pub(crate) fn sample_open(&mut self) {
        self.linear_result = Some(Ok(()));
        if let Some(f) = &mut self.form {
            f.expanded = Some(0);
            f.config = true;
        }
    }

    /// Ollama missing, and documents to move, searched for `search`.
    pub(crate) fn sample_folders(&mut self, search: &str, cx: &mut Context<Self>) {
        self.search = Some(v1::OllamaStatus {
            state: "unreachable".into(),
            ..Default::default()
        });
        self.placement
            .update(cx, |placement, cx| placement.sample_search(search, cx));
    }

    /// Accounts and a folder change, while the main window has a new session half made.
    pub(crate) fn sample_draft(&mut self) {
        let profile = |id: &str, label: &str| v1::ProfileRow {
            id: id.into(),
            label: label.into(),
            dir: format!("~/.claude-{id}"),
            ..Default::default()
        };
        self.profiles = Some(v1::ProfilesView {
            runners: vec![v1::ProfileRunner {
                id: "claude".into(),
                label: "Claude Code".into(),
                profiles: vec![profile("work", "Work"), profile("client", "Client")],
                ..Default::default()
            }],
            ..Default::default()
        });
        let status = |profile: &str, state: &str, email: &str| v1::ProfileStatus {
            runner: "claude".into(),
            profile: profile.into(),
            state: state.into(),
            email: email.into(),
            ..Default::default()
        };
        self.statuses = Some(vec![
            status("", "signed-in", "dev@example.com"),
            status("work", "signed-in", "work@example.com"),
            status("client", "signed-out", ""),
        ]);
        self.accounts.sample_session("harbour");
        self.drafting = true;
        self.restart = true;
    }

    pub(crate) fn sample_machines(&mut self, hosts: &[&str], attempt: Option<Attempt>) {
        self.machines.hosts = hosts.iter().map(|host| (*host).into()).collect();
        self.attempt = attempt;
    }
}
fn observe(field: &Entity<Input>, scroll: &gpui::ScrollHandle, cx: &mut Context<Settings>) {
    field.update(cx, |field, _| field.scroll = Some(scroll.clone()));
    cx.observe(field, |_, _, cx| cx.notify()).detach()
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

    // Catches the Dashboard's key landing on whichever page Settings opens at, or was left on.
    #[gpui::test]
    fn github_settings_opens_on_connections(cx: &mut gpui::TestAppContext) {
        let (bench, main) = crate::assembly::tests::Bench::open(cx);
        bench.change(main, |view| {
            view.chrome.slug.clear();
            std::sync::Arc::make_mut(&mut view.dashboard).signed_out = true;
        });
        for _ in 0..2 {
            let key = main.debug_bounds("github-settings").unwrap().center();
            main.simulate_click(key, Default::default());
            main.run_until_parked();
            let settings = bench.root.read_with(main, |w, _| w.settings.unwrap());
            let settings = settings.root(main).unwrap();
            settings.update(main, |s, _| {
                assert!(s.page == Page::Connections);
                s.page = Page::General;
            });
        }
    }

    // Catches a Settings window that opens, picks or installs something on this
    // computer for a daemon that is on another.
    #[gpui::test]
    fn remote_settings_have_no_control_that_acts_here(cx: &mut gpui::TestAppContext) {
        use crate::{session, session::View};
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for (machine, here) in [(Machine::default(), true), (Machine::away("forge"), false)] {
            let endpoint = std::path::PathBuf::new().into();
            let (commands, _, _task) = session::channels(endpoint, Mode::Normal);
            let mut view = View {
                status: State::Connected,
                rpc: Some(Rpc::away(&runtime, machine.clone())),
                machine,
                ..Default::default()
            };
            view.chrome.slug = "first".into();
            let (_sender, updates) = tokio::sync::watch::channel(std::sync::Arc::new(view));
            let (root, main) =
                cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
            root.update_in(main, |w, window, cx| w.open_settings(None, window, cx));
            main.run_until_parked();
            let handle = root.read_with(main, |w, _| w.settings.unwrap());
            let settings = handle.root(main).unwrap();
            let cx = &mut gpui::VisualTestContext::from_window(handle.into(), main);
            // A request has nowhere to go, so sending one leaves its failure behind.
            let spoke = |cx: &mut gpui::VisualTestContext| {
                for _ in 0..40 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    cx.run_until_parked();
                    if settings.update(cx, |s, _| !std::mem::take(&mut s.message).is_empty()) {
                        return true;
                    }
                }
                false
            };
            assert!(spoke(cx), "the first load is still going");
            settings.update(cx, |s, cx| {
                s.recovery.pending = None;
                s.profiles = Some(v1::ProfilesView {
                    can_choose_folder: true,
                    ..Default::default()
                });
                let view = v1::SettingsView {
                    linear: Some(Default::default()),
                    ..Default::default()
                };
                s.form = Some(Form::new(view, cx));
                assert_eq!(s.picker().is_some(), here);
                let root = s.form.as_ref().unwrap().root.clone();
                assert_eq!(s.choose(&root, CHOOSE).is_some(), here);
                s.page = Page::Connections;
                cx.notify();
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(cx.debug_bounds("add-owner").is_some());
            for control in ["open-config", "show-linear", "linear"] {
                assert_eq!(cx.debug_bounds(control).is_some(), here, "{control}");
            }
            settings.update(cx, |s, cx| {
                s.install_linear(cx);
                assert_eq!(s.installing, here);
                s.installing = false;
                s.open_config(cx);
            });
            assert_eq!(spoke(cx), here);
        }
    }
}
