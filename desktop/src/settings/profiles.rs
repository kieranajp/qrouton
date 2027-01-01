use super::*;
use crate::{machine::Here, session::request::Failure};
use v1::window_service_client::WindowServiceClient;

#[derive(Clone, PartialEq, Eq)]
struct Key {
    runner: String,
    id: String,
}
impl Key {
    fn new(runner: &str, id: &str) -> Self {
        Self {
            runner: runner.into(),
            id: id.into(),
        }
    }
    fn matches(&self, runner: &str, id: &str) -> bool {
        self.runner == runner && self.id == id
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Menu,
    Add,
    Rename,
    Delete,
}

/// What the user has typed or chosen for a profile, and not saved.
#[derive(PartialEq)]
pub(super) struct Typed {
    key: Key,
    name: String,
    folder: Option<String>,
}

struct Editor {
    key: Key,
    mode: Mode,
    /// The name that a profile had when its editor opened.
    was: String,
    name: Entity<Input>,
    last: String,
    suggested: Option<v1::ProfileSuggestion>,
    manual: Option<String>,
    /// Where the daemon's folders are not here to choose from.
    typed: Option<Entity<Input>>,
    choosing: bool,
    error: Option<String>,
    safe: FocusHandle,
}

impl Editor {
    fn ready(&self, cx: &App) -> bool {
        if self.choosing {
            return false;
        }
        let label = self.name.read(cx).text();
        match self.mode {
            Mode::Menu => false,
            Mode::Add => {
                self.last == label && self.suggested.as_ref().is_some_and(|s| !s.id.is_empty())
            }
            Mode::Rename => !self.key.id.is_empty() && !label.trim().is_empty(),
            Mode::Delete => !self.key.id.is_empty(),
        }
    }
    fn folder<'a>(&'a self, cx: &'a App) -> Option<&'a str> {
        self.typed
            .as_ref()
            .map(|field| field.read(cx).text().trim())
            .filter(|path| !path.is_empty())
            .or(self.manual.as_deref())
            .or_else(|| self.suggested.as_ref().map(|s| s.dir.as_str()))
    }
}

#[derive(Default)]
pub(super) struct Accounts {
    editor: Option<Editor>,
    generation: u64,
    pub(super) saving: bool,
    uncertain: bool,
    probe: u64,
    pub(super) notice: Option<String>,
    restore: Option<(Key, FocusHandle)>,
    focus_pending: bool,
    login: Option<Login>,
    session: String,
}

impl Accounts {
    pub(super) fn reconnect(&mut self, same: bool) {
        if !same {
            *self = Self {
                session: std::mem::take(&mut self.session),
                generation: self.generation + 1,
                ..Self::default()
            };
            return;
        }
        if self.saving {
            self.saving = false;
            self.uncertain = true;
            self.notice = Some(PROFILE_UNCERTAIN.into());
        }
        if self.login.take().is_some() {
            self.notice = Some(LOGIN_UNCERTAIN.into())
        }
        self.generation += 1;
        if let Some(editor) = &mut self.editor {
            editor.choosing = false;
            if editor.mode == Mode::Add {
                editor.last.clear();
                editor.suggested = None
            }
        }
    }
    pub(super) fn next_probe(&mut self) -> u64 {
        self.probe += 1;
        self.probe
    }
    pub(super) fn current(&self, ticket: u64) -> bool {
        self.probe == ticket
    }
    pub(super) fn refreshed(&mut self, view: &v1::ProfilesView) {
        if self.editor.as_ref().is_some_and(|e| {
            !view.runners.iter().any(|r| {
                r.id == e.key.runner
                    && (e.mode == Mode::Add || r.profiles.iter().any(|p| p.id == e.key.id))
            })
        }) {
            self.editor = None;
            self.generation += 1
        }
        self.uncertain = false
    }
    pub(super) fn typed(&self, cx: &App) -> Option<Typed> {
        let edit = self.editor.as_ref()?;
        if !matches!(edit.mode, Mode::Add | Mode::Rename) {
            return None;
        }
        let name = edit.name.read(cx).text().to_owned();
        let field = edit.typed.as_ref().map(|field| field.read(cx).text());
        let folder = field
            .filter(|path| !path.trim().is_empty())
            .or(edit.manual.as_deref());
        (name != edit.was || folder.is_some()).then(|| Typed {
            key: edit.key.clone(),
            name,
            folder: folder.map(str::to_owned),
        })
    }
    fn editor(&mut self, generation: u64) -> Option<&mut Editor> {
        if generation != self.generation {
            return None;
        }
        self.editor.as_mut()
    }
    pub(super) fn editing(&self, runner: &str) -> bool {
        self.editor.as_ref().is_some_and(|e| e.key.runner == runner)
    }
    pub(super) fn signing(&self, runner: &str, id: &str) -> bool {
        self.login
            .as_ref()
            .is_some_and(|l| l.key.matches(runner, id))
    }
}

struct Login {
    key: Key,
    session: String,
    tab: Option<String>,
    seen: bool,
    checking: bool,
}
impl Login {
    fn finished(&mut self, tabs: &v1::Surfaces, authoritative: bool) -> bool {
        let Some(id) = &self.tab else { return false };
        if self.session != tabs.session {
            return false;
        }
        if let Some(tab) = tabs.tabs.iter().find(|t| t.id == *id) {
            self.seen |= !authoritative;
            matches!(tab.status.as_str(), "succeeded" | "failed")
        } else {
            authoritative || self.seen
        }
    }
}

impl Settings {
    fn can_manage(&self) -> bool {
        self.rpc.active()
            && !self.installing
            && !self.accounts.saving
            && self.accounts.login.is_none()
            && !self.accounts.uncertain
    }
    pub(super) fn observe_accounts(
        &mut self,
        owner: &Entity<Workbench>,
        rpc: Option<&Rpc>,
        cx: &mut Context<Self>,
    ) {
        let view = &owner.read(cx).view;
        let slug = if rpc.is_some() {
            view.chrome.slug.as_str()
        } else {
            ""
        };
        let switched = self.accounts.session != slug;
        if switched {
            self.accounts.session = slug.to_owned();
            cx.notify()
        }
        if !rpc.is_some_and(|rpc| self.rpc.same_connection(rpc)) {
            return;
        }
        if let Some(login) = &mut self.accounts.login {
            if login.finished(&owner.read(cx).view.surfaces, false) {
                self.finish_login(None, cx);
            } else if switched {
                self.follow_login(false, cx)
            }
        } else if switched && self.page == Page::Agents {
            self.profiles(cx)
        }
    }
    fn finish_login(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.accounts.login = None;
        self.accounts.notice = error;
        self.profiles(cx);
        cx.notify()
    }
    fn login(&mut self, key: Key, cx: &mut Context<Self>) {
        if !self.can_manage() || self.draft_open(cx) {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let view = &owner.read(cx).view;
        if !view
            .rpc
            .as_ref()
            .is_some_and(|r| self.rpc.same_connection(r))
            || !matches!(view.status, State::Connected)
            || view.chrome.slug.is_empty()
        {
            return;
        }
        let session = view.chrome.slug.clone();
        let input = v1::ProfileServiceSignInRequest {
            runner: key.runner.clone(),
            id: key.id.clone(),
            session: Some(session.clone()),
        };
        self.accounts.notice = None;
        self.accounts.login = Some(Login {
            key,
            session: session.clone(),
            tab: None,
            seen: false,
            checking: false,
        });
        cx.notify();
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                Ok(ProfileServiceClient::new(rpc.channel)
                    .sign_in(rpc.identity.request(input))
                    .await?
                    .into_inner()
                    .window_id)
            },
            move |this, result, cx| {
                let id = match result {
                    Ok(id) if !id.is_empty() => id,
                    Err(e) => return this.finish_login(Some(e), cx),
                    _ => return this.finish_login(Some(LOGIN_UNCERTAIN.into()), cx),
                };
                let Some(login) = &mut this.accounts.login else {
                    return;
                };
                login.tab = Some(id);
                if let Some(owner) = this.owner.upgrade() {
                    let view = &owner.read(cx).view;
                    let here = view.chrome.slug == session
                        && matches!(view.status, State::Connected)
                        && view
                            .rpc
                            .as_ref()
                            .is_some_and(|r| this.rpc.same_connection(r));
                    let done = login.finished(&view.surfaces, false);
                    if here {
                        let _ = this.main.update(cx, |_, w, _| w.activate_window());
                    }
                    if done {
                        return this.finish_login(None, cx);
                    }
                }
                this.follow_login(false, cx);
            },
        )
    }

    // The owner streams only the current session. A tab can also close before its ID arrives.
    fn follow_login(&mut self, delay: bool, cx: &mut Context<Self>) {
        let Some(login) = &mut self.accounts.login else {
            return;
        };
        let Some(id) = login.tab.clone() else { return };
        if login.checking {
            return;
        }
        login.checking = true;
        let session = login.session.clone();
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                if delay {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await
                }
                Ok(WindowServiceClient::new(rpc.channel)
                    .surfaces(
                        rpc.identity
                            .request(v1::WindowServiceSurfacesRequest { session }),
                    )
                    .await?
                    .into_inner()
                    .surfaces)
            },
            move |this, result, cx| {
                let Some(login) = &mut this.accounts.login else {
                    return;
                };
                if login.tab.as_ref() != Some(&id) {
                    return;
                }
                login.checking = false;
                let Ok(Some(tabs)) = result else {
                    return this.finish_login(Some(LOGIN_UNCERTAIN.into()), cx);
                };
                if tabs.session != login.session {
                    return this.finish_login(Some(LOGIN_UNCERTAIN.into()), cx);
                }
                if login.finished(&tabs, true) {
                    this.finish_login(None, cx)
                } else if !login.seen || login.session != this.accounts.session {
                    this.follow_login(true, cx)
                }
            },
        );
    }
    pub(super) fn restore_account_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.accounts.focus_pending)
            && let Some((_, focus)) = self.accounts.restore.as_ref()
            && self.page == Page::Agents
            && !self.discard
            && !self.picker
        {
            focus.focus(window, cx)
        }
    }
    pub(super) fn profile_menu_open(&self) -> bool {
        self.accounts
            .editor
            .as_ref()
            .is_some_and(|e| e.mode == Mode::Menu)
    }
    pub(super) fn dismiss(&mut self, deleted: bool, cx: &mut Context<Self>) {
        let Some(mut edit) = self.accounts.editor.take() else {
            return;
        };
        self.accounts.generation += 1;
        if deleted {
            edit.key.id.clear()
        }
        if self.page == Page::Agents && !self.discard {
            self.accounts.restore = Some((edit.key, cx.focus_handle().tab_stop(true)));
            self.accounts.focus_pending = true;
        }
        cx.notify()
    }
    fn begin(
        &mut self,
        key: Key,
        mode: Mode,
        label: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage() || (key.id.is_empty() && mode != Mode::Add) {
            return;
        }
        if mode == Mode::Menu && self.accounts.editor.is_some() {
            return self.dismiss(false, cx);
        }
        self.accounts.generation += 1;
        let name = text(PROFILE_NAME, label.clone(), cx);
        observe(&name, self.scroll(), cx);
        cx.observe(&name, |this, _, cx| this.suggest(cx)).detach();
        let safe = cx.focus_handle().tab_stop(true);
        if mode == Mode::Menu {
            self.open_menu(w, cx);
        } else if mode == Mode::Delete {
            safe.focus(w, cx)
        } else if mode != Mode::Menu {
            name.read(cx).focus.clone().focus(w, cx)
        }
        let typed = (mode == Mode::Add && !self.here()).then(|| {
            let field = text(PROFILE_FOLDER, String::new(), cx);
            observe(&field, self.scroll(), cx);
            field
        });
        self.accounts.editor = Some(Editor {
            typed,
            mode,
            was: label,
            key,
            name,
            last: String::new(),
            manual: None,
            suggested: None,
            error: None,
            choosing: false,
            safe,
        });
        cx.notify();
    }
    pub(super) fn suggest(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.accounts.editor.as_mut() else {
            return;
        };
        let label = edit.name.read(cx).text().to_owned();
        if edit.mode != Mode::Add
            || edit.choosing
            || label == edit.last
            || self.accounts.saving
            || !self.rpc.active()
        {
            return;
        }
        edit.last = label.clone();
        edit.error = None;
        edit.suggested = None;
        self.accounts.generation += 1;
        let ticket = self.accounts.generation;
        if label.trim().is_empty() {
            return;
        }
        let runner = edit.key.runner.clone();
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                Ok(ProfileServiceClient::new(rpc.channel)
                    .suggest(
                        rpc.identity
                            .request(v1::ProfileServiceSuggestRequest { runner, label }),
                    )
                    .await?
                    .into_inner()
                    .suggestion)
            },
            move |this, result, _| {
                let Some(edit) = this.accounts.editor(ticket) else {
                    return;
                };
                match result {
                    Ok(Some(s)) if !s.id.is_empty() => edit.suggested = Some(s),
                    Ok(_) => edit.error = Some(NAME_ERROR.into()),
                    Err(e) => edit.error = Some(e),
                }
            },
        )
    }
    pub(super) fn picker(&self) -> Option<Here> {
        let here = self.rpc.machine.here()?;
        self.profiles
            .as_ref()
            .is_some_and(|v| v.can_choose_folder)
            .then_some(here)
    }
    fn choose_profile(&mut self, cx: &mut Context<Self>) {
        let Some(here) = self.picker().filter(|_| self.can_manage()) else {
            return;
        };
        let Some(edit) = &mut self.accounts.editor else {
            return;
        };
        if edit.choosing {
            return;
        }
        edit.choosing = true;
        self.accounts.generation += 1;
        let ticket = self.accounts.generation;
        let result = crate::setup::prompt_folder(here, cx);
        cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |this, cx| {
                let Some(edit) = this.accounts.editor(ticket) else {
                    return;
                };
                edit.choosing = false;
                if edit.suggested.is_none() {
                    edit.last.clear()
                }
                this.suggest(cx);
                let Some(edit) = &mut this.accounts.editor else {
                    return;
                };
                match result {
                    Ok(Some(dir)) => {
                        edit.manual = Some(dir);
                        edit.error = None
                    }
                    Ok(None) => (),
                    Err(()) => edit.error = Some(FOLDER_ERROR.into()),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn profile_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = &self.accounts.editor else {
            return false;
        };
        if key == "escape" {
            if !self.accounts.saving {
                self.dismiss(false, cx)
            }
            return true;
        }
        if key == "enter" && edit.name.read(cx).focus.is_focused(w) {
            self.submit_profile(cx);
            return true;
        }
        false
    }
    fn submit_profile(&mut self, cx: &mut Context<Self>) {
        if !self.can_manage() {
            return;
        }
        let Some(edit) = &self.accounts.editor else {
            return;
        };
        if !edit.ready(cx) {
            return;
        }
        let Key { runner, id } = edit.key.clone();
        let mode = edit.mode;
        let label = edit.name.read(cx).text().to_owned();
        let dir = edit.folder(cx).unwrap_or_default().into();
        self.accounts.next_probe();
        self.accounts.saving = true;
        self.accounts.notice = None;
        self.rpc.dispatch(
            cx,
            |rpc| async move {
                let mut client = ProfileServiceClient::new(rpc.channel);
                let identity = rpc.identity;
                let view = match mode {
                    Mode::Add => {
                        client
                            .add(identity.request(v1::ProfileServiceAddRequest {
                                input: Some(v1::ProfileInput { runner, label, dir }),
                            }))
                            .await?
                            .into_inner()
                            .view
                    }
                    Mode::Rename => {
                        client
                            .rename(identity.request(v1::ProfileServiceRenameRequest {
                                runner,
                                id,
                                label,
                            }))
                            .await?
                            .into_inner()
                            .view
                    }
                    Mode::Delete => {
                        client
                            .delete(
                                identity.request(v1::ProfileServiceDeleteRequest { runner, id }),
                            )
                            .await?
                            .into_inner()
                            .view
                    }
                    Mode::Menu => unreachable!(),
                };
                view.ok_or_else(|| tonic::Status::internal(PROFILE_UNCERTAIN))
            },
            move |this, r, cx| {
                this.accounts.saving = false;
                // A failed reply may still have changed something.
                let _ = this.owner.update(cx, |main, cx| main.accounts_changed(cx));
                match r {
                    Ok(view) => {
                        this.profiles = Some(view);
                        this.dismiss(mode == Mode::Delete, cx);
                        this.profiles(cx);
                    }
                    Err(e) => {
                        this.accounts.uncertain =
                            !matches!(&e,Failure::Service(s) if !qrouton_rpc::transient(s));
                        if let Some(edit) = &mut this.accounts.editor {
                            edit.error = Some(e.message().into())
                        }
                        if this.accounts.uncertain {
                            this.accounts.notice = Some(PROFILE_UNCERTAIN.into());
                            this.profiles(cx);
                        }
                    }
                }
                // Closing may have waited for this.
                this.pump(cx);
            },
        );
        cx.notify()
    }
}
impl Settings {
    fn profile_action(
        &self,
        key: Control,
        enabled: bool,
        handler: impl Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> ui::Action {
        if enabled && self.can_manage() {
            key.on_activate(cx.listener(handler)).reveal(self.scroll())
        } else {
            key.disabled()
        }
    }
    fn origin_key(&self, action: Control, key: &Key) -> Control {
        if let Some((target, focus)) = &self.accounts.restore
            && target == key
        {
            action.track(focus)
        } else {
            action
        }
    }
    pub(super) fn profile_rows(&self, r: &v1::ProfileRunner, cx: &mut Context<Self>) -> Div {
        let mut body = column().gap_0().flex_none();
        let active = self.accounts.editor.as_ref();
        let slug = &self.accounts.session;
        let free = active.is_none();
        for p in std::iter::once(None).chain(r.profiles.iter().map(Some)) {
            let (name, id) = p.map_or((DEFAULT, ""), |p| (&p.label, &p.id));
            let key = Key::new(&r.id, id);
            let edit = active.filter(|e| e.key == key && e.mode != Mode::Add);
            let mut info = column().child(name.to_owned());
            if let Some(p) = p {
                info = info
                    .child(code(p.dir.clone()))
                    .child(small().child(usage(p.sessions, p.uncounted)))
            } else {
                info = info.child(small().child(USUAL))
            }
            let (status, out) = self.sign_in(&r.id, id);
            let color = if out { GOLD } else { DIM };
            let signed = status.starts_with(SIGNED_IN);
            let badge = row()
                .min_w_0()
                .text_color(rgb(color))
                .child(icon(
                    if out {
                        Icon::Alert
                    } else if signed {
                        Icon::Done
                    } else {
                        Icon::Working
                    },
                    color,
                ))
                .child(div().min_w_0().child(status));
            let mut line = self
                .flow()
                .min_h(units(54.))
                .py(units(10.))
                .when(p.is_some(), divider)
                .child(info.when(!self.stacked, |d| d.flex_1()))
                .child(badge.when(!self.stacked, |d| d.max_w(units(230.))));
            let login = if self.accounts.signing(&r.id, id) {
                SIGNING_IN
            } else if signed {
                LOGIN_AGAIN
            } else {
                LOGIN
            };
            let start = Control::button(format!("login-{}-{id}", r.id), login, Button::Neutral)
                .named(profile_action(login, &r.label, name));
            let target = key.clone();
            let mut actions = row().child(self.profile_action(
                start,
                !slug.is_empty() && free && !self.drafting,
                move |this, _, _, cx| this.login(target.clone(), cx),
                cx,
            ));
            let anchor = ui::MenuKey::default();
            if !id.is_empty() {
                let button = Control::feature(
                    format!("profile-{}-{id}", r.id),
                    profile_action(PROFILE_MENU, &r.label, name),
                )
                .content(|d| {
                    d.aria_expanded(edit.is_some())
                        .px_0()
                        .size(units(26.))
                        .child(icon(Icon::More, DIM))
                });
                let button = self.origin_key(button, &key).menu_key(&anchor);
                let name = name.to_owned();
                actions = actions.child(self.profile_action(
                    button,
                    free || edit.is_some_and(|e| e.mode == Mode::Menu),
                    move |this, _, w, cx| this.begin(key.clone(), Mode::Menu, name.clone(), w, cx),
                    cx,
                ));
            }
            line = line.child(actions);
            body = body.child(line);
            if let Some(edit) = edit {
                if edit.mode == Mode::Menu {
                    let mut list = column();
                    for (id, caption, mode, kind) in [
                        ("rename-profile", RENAME, Mode::Rename, ui::MenuItem::Action),
                        (
                            "delete-profile",
                            DELETE,
                            Mode::Delete,
                            ui::MenuItem::Destructive,
                        ),
                    ] {
                        if mode == Mode::Delete {
                            list = list.child(ui::separator());
                        }
                        let key = edit.key.clone();
                        let name = name.to_owned();
                        list = list.child(
                            Control::menu(id, caption, kind)
                                .menu_focus(&self.menu_focus)
                                .on_activate(cx.listener(move |this, _, w, cx| {
                                    this.begin(key.clone(), mode, name.clone(), w, cx)
                                })),
                        );
                    }
                    body = body.child(self.choices(anchor, 168., list, cx));
                } else {
                    body = body.child(self.profile_editor(edit, r, p, cx))
                }
            }
        }
        let key = Key::new(&r.id, "");
        let add = self.origin_key(
            Control::add_item("add-profile", ADD_PROFILE).named(profile_action(
                ADD_PROFILE,
                &r.label,
                DEFAULT,
            )),
            &key,
        );
        let hint = if self.drafting {
            DRAFT_LOGIN.to_string()
        } else if slug.is_empty() {
            DASHBOARD_LOGIN.to_string()
        } else {
            login_destination(slug)
        };
        body = body.child(
            divider(self.flow())
                .py(units(13.))
                .child(self.profile_action(
                    add,
                    free,
                    move |this, _, w, cx| this.begin(key.clone(), Mode::Add, String::new(), w, cx),
                    cx,
                ))
                .child(small().min_w_0().child(format!("{MANAGE} {hint}"))),
        );
        if let Some(edit) = active.filter(|e| e.mode == Mode::Add && e.key.runner == r.id) {
            body = body.child(self.profile_editor(edit, r, None, cx))
        }
        body
    }
    fn profile_editor(
        &self,
        e: &Editor,
        r: &v1::ProfileRunner,
        p: Option<&v1::ProfileRow>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = column()
            .flex_none()
            .bg(rgb(MENU))
            .rounded(units(RADIUS))
            .gap(units(8.))
            .p(units(14.))
            .mb(units(12.));
        let mut actions = row().flex_wrap().justify_end();
        let name = p.map_or(DEFAULT, |p| p.label.as_str());
        let action = |id, caption, button| {
            Control::button(id, caption, button).named(profile_action(caption, &r.label, name))
        };
        if self.accounts.saving {
            return panel.child(SAVING);
        }
        let cancel = |this: &mut Self,
                      _: &gpui::ClickEvent,
                      _: &mut Window,
                      cx: &mut Context<Self>| this.dismiss(false, cx);
        if let Some(p) = p
            && e.mode == Mode::Delete
        {
            panel = panel
                .child(tight(heading(Metrics(16., 22.))).child(deleting(&p.label)))
                .child(pinned(&p.id, p.sessions, p.uncounted))
                .child(code(p.dir.clone()));
            actions = actions
                .child(self.profile_action(
                    action("confirm-delete", DELETE_PROFILE, Button::Danger),
                    e.ready(cx),
                    |this, event, _, cx| {
                        if ui::safe_enter(event) {
                            this.dismiss(false, cx)
                        } else {
                            this.submit_profile(cx)
                        }
                    },
                    cx,
                ))
                .child(
                    action("keep-profile", KEEP, Button::Primary)
                        .track(&e.safe)
                        .on_activate(cx.listener(cancel))
                        .reveal(self.scroll()),
                )
        } else {
            panel = panel.child(PROFILE_NAME).child(row().child(e.name.clone()));
            if e.mode == Mode::Add {
                if let Some(s) = &e.suggested {
                    panel = panel.child(
                        small()
                            .debug_selector(|| "profile-suggestion".into())
                            .child(profile_id(&s.id)),
                    )
                }
                let mut path = self.flow().child(
                    code(e.folder(cx).unwrap_or_default().to_owned())
                        .when(!self.stacked, |d| d.flex_1()),
                );
                if self.picker().is_some() {
                    path = path.child(self.profile_action(
                        action("choose-profile", CHOOSE, Button::Neutral),
                        !e.choosing,
                        |this, _, _, cx| this.choose_profile(cx),
                        cx,
                    ));
                }
                panel = panel
                    .child(path)
                    .children(e.typed.clone().map(|field| mono(row()).child(field)))
            }
            panel = panel.child(small().child(PROFILE_LOCKED));
            actions = actions
                .child(
                    action("cancel-profile", strings::CANCEL, Button::Neutral)
                        .on_activate(cx.listener(cancel))
                        .reveal(self.scroll()),
                )
                .child(self.profile_action(
                    action(
                        "submit-profile",
                        if e.mode == Mode::Add { ADD } else { SAVE_NAME },
                        Button::Primary,
                    ),
                    e.ready(cx),
                    |this, _, _, cx| this.submit_profile(cx),
                    cx,
                ));
        }
        if let Some(error) = &e.error {
            panel = panel.child(warning(error.clone()).debug_selector(|| "profile-error".into()))
        }
        panel.child(actions)
    }
}

#[cfg(test)]
impl Accounts {
    pub(super) fn sample_session(&mut self, slug: &str) {
        self.session = slug.into();
    }
}

#[cfg(test)]
impl Settings {
    /// Opens the editor for a new profile, or for one with this name, and returns its
    /// fields for the name and the folder.
    pub(crate) fn profile_for_test(
        &mut self,
        named: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Input>, Option<Entity<Input>>) {
        let (key, mode) = if named.is_empty() {
            (Key::new("codex", ""), Mode::Add)
        } else {
            (Key::new("codex", "work"), Mode::Rename)
        };
        self.accounts.editor = None;
        self.begin(key, mode, named.into(), window, cx);
        let editor = self.accounts.editor.as_ref().unwrap();
        (editor.name.clone(), editor.typed.clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn login() -> Login {
        Login {
            key: Key::new("codex", ""),
            session: "first".into(),
            tab: None,
            seen: false,
            checking: false,
        }
    }

    #[test]
    fn login_catches_early_exit_and_closure_but_ignores_other_tabs_and_sessions() {
        let mut login = login();
        let mut tabs = v1::Surfaces {
            session: "first".into(),
            tabs: vec![v1::Tab {
                id: "1".into(),
                status: "failed".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!login.finished(&tabs, false));
        login.tab = Some("1".into());
        assert!(login.finished(&tabs, false));
        tabs.session = "second".into();
        assert!(!login.finished(&tabs, true));
        tabs.session = "first".into();
        login.tab = Some("2".into());
        login.seen = false;
        assert!(!login.finished(&tabs, false));
        assert!(login.finished(&tabs, true));
        tabs.tabs[0].id = "2".into();
        tabs.tabs[0].status = "running".into();
        assert!(!login.finished(&tabs, true));
        let delayed = v1::Surfaces {
            session: "first".into(),
            ..Default::default()
        };
        assert!(!login.finished(&delayed, false));
        assert!(!login.finished(&tabs, false));
        tabs.tabs.clear();
        assert!(login.finished(&tabs, false));
    }

    #[test]
    fn reconnect_cancels_login_and_fences_uncertain_edits_until_refresh() {
        let mut a = Accounts {
            saving: true,
            login: Some(login()),
            ..Default::default()
        };
        let old = a.next_probe();
        a.reconnect(true);
        assert!(!a.saving && a.uncertain && a.login.is_none());
        let current = a.next_probe();
        assert!(!a.current(old) && a.current(current));
        a.refreshed(&Default::default());
        assert!(!a.uncertain);
    }

    #[gpui::test]
    fn reopened_profile_ignores_late_suggestions_and_never_renames_or_deletes_default(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let mut a = Accounts {
                generation: 3,
                editor: Some(Editor {
                    mode: Mode::Add,
                    was: String::new(),
                    key: Key::new("codex", ""),
                    name: text(PROFILE_NAME, "work".into(), cx),
                    last: "work".into(),
                    suggested: Some(v1::ProfileSuggestion {
                        id: "work".into(),
                        dir: "default".into(),
                    }),
                    manual: Some("chosen".into()),
                    typed: None,
                    choosing: false,
                    error: None,
                    safe: cx.focus_handle(),
                }),
                ..Default::default()
            };
            assert!(a.editor(2).is_none());
            let e = a.editor(3).unwrap();
            assert_eq!(e.folder(cx), Some("chosen"));
            assert!(e.ready(cx));
            // Catches a folder typed for another machine being ignored.
            e.typed = Some(text(PROFILE_FOLDER, " /srv/work ".into(), cx));
            assert_eq!(e.folder(cx), Some("/srv/work"));
            e.typed = Some(text(PROFILE_FOLDER, " ".into(), cx));
            assert_eq!(e.folder(cx), Some("chosen"));
            e.choosing = true;
            assert!(!e.ready(cx));
            e.choosing = false;
            e.last = "stale".into();
            assert!(!e.ready(cx));
            for mode in [Mode::Rename, Mode::Delete] {
                e.mode = mode;
                assert!(!e.ready(cx))
            }
            a.reconnect(false);
            assert!(a.editor.is_none());
        })
    }

    // Catches an account changed in Settings that the form is never told about, and a
    // close that waits for good once the change has failed.
    #[gpui::test]
    fn an_account_change_reaches_the_open_draft(cx: &mut gpui::TestAppContext) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (bench, cx) = crate::assembly::tests::Bench::open(cx);
        bench.new_session(cx);
        bench.root.update_in(cx, |w, window, cx| {
            w.open_settings(Some(Page::Agents), window, cx)
        });
        bench.draw(cx);
        let handle = bench.root.read_with(cx, |w, _| w.settings.unwrap());
        let asked = bench.asked(cx);
        handle
            .update(cx, |s, window, cx| {
                s.clean_for_test(cx);
                s.rpc = Rpc::unreachable(&runtime);
                s.profile_for_test("Client", window, cx);
                s.submit_profile(cx);
                assert!(s.accounts.saving);
                assert!(!s.allow_close(cx) && !s.discard);
            })
            .unwrap();
        for _ in 0..400 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.run_until_parked();
            if bench.asked(cx) != asked {
                // The name typed is the one it had, so there is nothing to ask about.
                let open = handle.update(cx, |_, _, _| ()).is_ok();
                assert!(!open, "closing never went on after the save");
                return;
            }
        }
        panic!("the form was not told");
    }

    // Catches a sign-in that opens under the form, or a restart that ends the draft.
    #[gpui::test]
    fn signing_in_and_restarting_wait_for_an_open_draft(cx: &mut gpui::TestAppContext) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (bench, cx) = crate::assembly::tests::Bench::open(cx);
        bench.new_session(cx);
        bench.root.update_in(cx, |w, window, cx| {
            w.open_settings(Some(Page::Agents), window, cx)
        });
        bench.draw(cx);
        let handle = bench.root.read_with(cx, |w, _| w.settings.unwrap());
        let settings = handle.root(cx).unwrap();
        for drafting in [true, false] {
            settings.update(cx, |s, cx| {
                s.clean_for_test(cx);
                assert_eq!(s.drafting, drafting);
                s.login(Key::new("codex", ""), cx);
                assert_eq!(s.accounts.login.is_none(), drafting);
                // A restart that is sent has nowhere to go, and leaves its failure behind.
                s.rpc = Rpc::unreachable(&runtime);
                s.message.clear();
                s.restart(cx);
            });
            let mut sent = false;
            for _ in 0..if drafting { 20 } else { 400 } {
                std::thread::sleep(std::time::Duration::from_millis(10));
                cx.run_until_parked();
                sent |= settings.read_with(cx, |s, _| !s.message.is_empty());
                if sent {
                    break;
                }
            }
            assert_eq!(sent, !drafting);
            if drafting {
                cx.simulate_keystrokes("escape");
                bench.draw(cx);
            }
        }
    }
}
