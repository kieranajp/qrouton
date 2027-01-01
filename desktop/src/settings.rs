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
mod draft;
mod folders;
mod general;
mod layout;
mod machines;
mod profiles;
mod restart;
mod save;
mod search;
mod stickers;
#[cfg(test)]
mod tests;

use agents::Commands;
use draft::{Draft, Seen, distinct_runners};
pub(crate) use layout::Page;
use layout::*;
use save::{After, Change, Edit, Entry, Item, Overrides, Row, Sent, Target, Trouble, Undo};
use strings::prefs::*;

impl Workbench {
    /// Whether Settings has nothing unsaved. If it is in the way of a swap, it carries
    /// that on once it has saved, or the user agrees to lose the edits.
    pub(crate) fn settings_can_close(&self, swap: Option<u64>, cx: &mut Context<Self>) -> bool {
        let Some(handle) = self.settings else {
            return true;
        };
        handle
            .update(cx, |settings, window, cx| {
                let allowed = settings.allow_leave(swap, cx);
                if !allowed && settings.after.is_none() {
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

    /// The same, for closing this window or all of qrouton, which goes on after a save.
    pub(crate) fn settings_let_go(&self, quit: bool, cx: &mut Context<Self>) -> bool {
        let gone = self.settings_can_close(None, cx);
        if !gone && let Some(settings) = self.settings {
            let _ = settings.update(cx, |settings, _, _| {
                if settings.after.is_some() {
                    settings.after = Some(After::Main { quit });
                }
            });
        }
        gone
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
        .await?
        .into_inner();
    Ok((
        saved.result.is_some_and(|r| r.restart_required),
        // Nothing was refused, so this must read as a save that nobody has confirmed.
        load(rpc)
            .await
            .map_err(|error| tonic::Status::unavailable(error.message()))?,
    ))
}

struct Shared {
    missing_path: Option<String>,
    editing: bool,
    name: Entity<Input>,
    path: Entity<Input>,
    orgs: Entity<Input>,
    seen: Option<v1::ThoughtsRow>,
}
struct Sticker {
    id: String,
    label: Entity<Input>,
    symbol: String,
    colour: String,
    seen: Option<v1::Sticker>,
}
/// All that can be lost with this window, as typed.
#[derive(PartialEq)]
struct Edits {
    form: Vec<(Target, String)>,
    profile: Option<profiles::Typed>,
}

struct Form {
    base: v1::SettingsView,
    seen: Seen,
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
        distinct_runners(&mut base);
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
            seen: Seen::new(&base),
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
    loading: bool,
    /// The changes that are saved one after another, and the one being saved.
    waiting: std::collections::VecDeque<Sent>,
    sending: Option<Sent>,
    /// A change whose answer was lost with the connection.
    doubt: Option<Sent>,
    troubles: Vec<Trouble>,
    undo: Option<Undo>,
    saved: Option<std::time::Instant>,
    after: Option<After>,
    /// The item that has the keyboard, which is saved when it is left.
    editing: Option<Target>,
    choose_root: FocusHandle,
    own: gpui::AnyWindowHandle,
    #[cfg(test)]
    store: Option<tests::Daemon>,
    restart: bool,
    running: restart::Running,
    watching: bool,
    /// Whether the main window has a new session half made, copied for drawing.
    drafting: bool,
    discard: bool,
    /// The swap to carry on with once there is nothing to lose. Without one, the question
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
            loading: false,
            waiting: Default::default(),
            sending: None,
            doubt: None,
            troubles: Vec::new(),
            undo: None,
            saved: None,
            after: None,
            editing: None,
            choose_root: cx.focus_handle().tab_stop(true),
            own: window.window_handle(),
            #[cfg(test)]
            store: None,
            restart: false,
            running: Default::default(),
            watching: false,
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
        cx.observe_window_activation(window, |this, window, cx| {
            // Another window or a text editor may have changed the file.
            if window.is_window_active() && !this.saving() && !this.unsaved(cx) {
                this.reload(cx)
            }
        })
        .detach();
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
            if self.after.is_some() && !self.rpc.active() {
                self.go_on(cx);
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
        self.loading = false;
        // It may have been saved, so it is compared and never sent again.
        self.doubt = self.sending.take().or(self.doubt.take());
        if same_instance {
            self.placement.update(cx, |p, cx| p.rebind(rpc.clone(), cx));
        } else {
            self.placement = cx.new(|cx| Placement::new(rpc.clone(), true, cx));
        }
        self.reload(cx);
        self.page(self.page, cx);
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
    fn status(&self) -> String {
        if self.alone() {
            String::new()
        } else if !self.rpc.active() {
            strings::SETTINGS_OFFLINE.into()
        } else {
            self.message.clone()
        }
    }
    fn observe_fields(&self, cx: &mut Context<Self>) {
        let Some(f) = &self.form else { return };
        for (target, field) in f.fields() {
            if field.read(cx).scroll.is_none() {
                let page = match target {
                    Target::Editor | Target::Chime => Page::General,
                    Target::Json | Target::Command(_) => Page::Agents,
                    Target::NewOwner | Target::Owner(_) => Page::Connections,
                    Target::Root | Target::Thoughts | Target::Shared(_) => Page::Folders,
                    Target::Sticker(_) => Page::Stickers,
                };
                observe(field, &self.scroll[page as usize], cx);
            }
        }
    }
    pub(crate) fn checking(&self, cx: &App) -> bool {
        self.rpc.active() && self.placement.read(cx).checking
    }
    /// Whether closing this window loses something.
    fn unsaved(&self, cx: &App) -> bool {
        self.saving()
            || self.doubt.is_some()
            || self
                .form
                .as_ref()
                .is_some_and(|f| !f.unsaved(cx).is_empty())
            || self.accounts.typed(cx).is_some()
    }
    fn edits(&self, cx: &App) -> Edits {
        let form = self.form.as_ref().map(|form| form.unsaved(cx));
        Edits {
            form: form.unwrap_or_default(),
            profile: self.accounts.typed(cx),
        }
    }
    /// The item whose field, or key to fill it, has the keyboard.
    fn focused(&self, window: &Window, cx: &App) -> Option<(Target, Option<Entity<Input>>)> {
        let form = self.form.as_ref()?;
        if self.choose_root.is_focused(window) {
            return Some((Target::Root, None));
        }
        let mut fields = form.fields();
        let (target, field) = fields.find(|(_, field)| field.read(cx).in_use(window))?;
        Some((target, Some(field.clone())))
    }
    /// Saves the item that the keyboard has left for another part of this window. GPUI's
    /// own blur would also come when the user looks at another app.
    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.discard {
            return;
        }
        let now = self.focused(window, cx).map(|(target, _)| target);
        if self.editing == now {
            return;
        }
        if let Some(left) = std::mem::replace(&mut self.editing, now) {
            cx.defer_in(window, move |this, _, cx| this.commit(&left, false, cx));
        }
    }
    fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.allow_leave(None, cx)
    }
    pub(crate) fn asks_to_discard(&self, swap: u64) -> bool {
        self.swap == Some(swap) && (self.discard || self.after == Some(After::Swap))
    }
    fn allow_leave(&mut self, swap: Option<u64>, cx: &mut Context<Self>) -> bool {
        self.after = None;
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
        self.commit_all(cx);
        if (self.accounts.saving || self.saving()) && self.rpc.active() && self.form.is_some() {
            self.discard = false;
            self.after = Some(match swap {
                Some(_) => After::Swap,
                None => After::Close,
            });
            self.swap = swap;
            cx.notify();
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
    /// Reads the settings again, and keeps what is typed.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.sending.is_some() || !self.rpc.active() {
            return;
        }
        self.loading = true;
        cx.notify();
        #[cfg(test)]
        if let Some(store) = self.store.clone() {
            cx.spawn(async move |this, cx| {
                let view = save::Store::load(&store).await;
                let view = view.map_err(|error| error.message().to_owned());
                let _ = this.update(cx, |this, cx| this.loaded(view, cx));
            })
            .detach();
            return;
        }
        request(cx, &self.rpc, load, Self::loaded);
    }
    fn loaded(&mut self, view: Result<v1::SettingsView, String>, cx: &mut Context<Self>) {
        self.loading = false;
        let first = self.form.is_none();
        let doubt = self.doubt.take();
        match view {
            Ok(view) => {
                self.message.clear();
                match doubt {
                    Some(sent) => {
                        let outcome = save::judge(&sent.change, view);
                        self.finish(sent, outcome, cx)
                    }
                    None => self.take_in(view, cx),
                }
                if first {
                    self.page(self.page, cx);
                }
            }
            Err(error) => {
                if let Some(sent) = doubt {
                    self.finish(sent, save::Outcome::Unconfirmed(None), cx);
                }
                self.message = error;
            }
        }
        self.pump(cx);
        cx.notify();
    }
    fn zoom(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        if !self.rpc.active() {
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
        let field = if self.discard {
            None
        } else {
            self.focused(window, cx)
        };
        if e.keystroke.key == "enter"
            && let Some((target, Some(_))) = &field
        {
            if *target == Target::NewOwner {
                self.add_owner(cx)
            } else {
                self.commit(target, true, cx)
            }
        } else if e.keystroke.key == "enter"
            && !e.is_held
            && !self.discard
            && self.enter_machine(window, cx)
        {
        } else if e.keystroke.key == "escape" {
            if self.discard {
                self.keep_editing(window, cx)
            } else if let Some((target, Some(field))) = &field
                && self
                    .form
                    .as_ref()
                    .is_some_and(|f| f.saved_text(field) != field.read(cx).text())
            {
                self.revert(target, field, cx)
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
        if !self.rpc.active() {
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
        if !self.rpc.active() {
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
        if !self.here() || !self.rpc.active() {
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
        if !self.here() || !self.rpc.active() || self.installing {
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
    fn next_probe(&mut self) -> u64 {
        self.probe += 1;
        self.probe
    }
    fn current(&self, ticket: u64) -> bool {
        self.probe == ticket && self.rpc.active()
    }
    fn page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.commit_all(cx);
        }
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
        self.watch_running(cx);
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
        this.loading = false;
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

    /// Accounts, with the session they sign in from, and no session for none.
    pub(crate) fn sample_accounts(&mut self, session: &str) {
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
        self.accounts.sample_session(session);
    }

    /// Accounts and a folder change, while the main window has a new session half made.
    pub(crate) fn sample_draft(&mut self) {
        self.sample_accounts("harbour");
        self.drafting = true;
        self.restart = true;
    }

    /// The page as it looks after a change of this kind.
    pub(crate) fn sample_change(&mut self, case: &str, cx: &mut Context<Self>) {
        let refused = |target, change| Trouble {
            target,
            change,
            kind: save::Kind::Refused("editor: no such program: kode".into()),
        };
        let counted = |agents, shells| restart::Running::Counted {
            agents,
            shells,
            commands: 0,
        };
        self.watching = true;
        match case {
            "saved" => self.saved = Some(std::time::Instant::now()),
            "refused" => {
                let form = self.form.as_ref().unwrap();
                form.editor
                    .update(cx, |field, cx| field.set("kode {path}".into(), cx));
                let change = form.change(&Target::Editor, cx).unwrap();
                self.troubles.push(refused(Target::Editor, change));
            }
            "blocked" => (self.restart, self.running) = (true, counted(2, 1)),
            "ready" => (self.restart, self.running) = (true, counted(0, 0)),
            "undo" => self.remove_sticker(1, cx),
            _ => {
                let new = v1::Sticker {
                    symbol: "dot".into(),
                    colour: "green".into(),
                    ..Default::default()
                };
                let form = self.form.as_mut().unwrap();
                form.selected = form.stickers.len();
                form.stickers.push(Sticker::new(new, cx));
            }
        }
        cx.notify();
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
