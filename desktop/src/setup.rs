use crate::strings;
mod owners;
mod placement;
mod scene;
mod stack;
pub use crate::text_input::Input;
pub(crate) use placement::Placement;

use crate::{
    machine::Here,
    session::{Mode, Rpc, State, request::Failure},
    svg::Drawing,
    theme::*,
    ui::{self, Button, Control, KeySize},
    window::Workbench,
};
use gpui::{
    App, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    PathPromptOptions, RenderImage, Window, div, prelude::*, rgb,
};
use owners::{Owner, Owners};
use qrouton_rpc::v1::{
    self, assembly_service_client::AssemblyServiceClient,
    first_run_service_client::FirstRunServiceClient,
    settings_service_client::SettingsServiceClient,
};
use stack::Stack;
use std::{sync::Arc, time::Instant};
use tonic::Status;

pub(crate) fn request<
    T: 'static,
    R: Send + 'static,
    F: Future<Output = Result<R, Status>> + Send + 'static,
>(
    cx: &mut Context<T>,
    rpc: &Rpc,
    run: impl FnOnce(Rpc) -> F,
    done: impl FnOnce(&mut T, Result<R, String>, &mut Context<T>) + 'static,
) {
    rpc.dispatch(cx, run, move |this, result, cx| {
        done(this, result.map_err(|e| e.message().to_owned()), cx)
    });
}

pub(crate) async fn load(rpc: Rpc) -> Result<v1::SettingsView, Status> {
    SettingsServiceClient::new(rpc.channel)
        .load(rpc.identity.request(v1::SettingsServiceLoadRequest {}))
        .await?
        .into_inner()
        .view
        .ok_or_else(|| Status::data_loss("No settings returned."))
}

pub(crate) fn text(label: &'static str, value: String, cx: &mut App) -> Entity<Input> {
    cx.new(|cx| Input::new(label, value, cx))
}

pub(crate) fn orgs(value: &str) -> Vec<String> {
    value
        .split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn folder(here: Option<Here>, field: &Entity<Input>) -> Div {
    row()
        .flex_none()
        .child(field.clone())
        .children(here.map(|here| choose_folder(here, field, strings::prefs::CHOOSE)))
}
/// Shows this computer's folders, so it is no use for a daemon elsewhere.
pub(crate) fn prompt_folder(
    _: Here,
    cx: &App,
) -> impl Future<Output = Result<Option<String>, ()>> + use<> {
    let result = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Choose folder".into()),
    });
    async move {
        match result.await {
            Ok(Ok(Some(mut paths))) => paths
                .pop()
                .and_then(|path| path.into_os_string().into_string().ok())
                .map(Some)
                .ok_or(()),
            Ok(Ok(None)) => Ok(None),
            _ => Err(()),
        }
    }
}
pub(crate) fn choose_folder(
    here: Here,
    field: &Entity<Input>,
    label: &'static str,
) -> crate::ui::Action {
    let target = field.downgrade();
    Control::button(("folder", field.entity_id()), label, Button::Neutral).on_activate(
        move |_, _, cx| {
            let result = prompt_folder(here, cx);
            let target = target.clone();
            cx.spawn(async move |cx| {
                let selected = match result.await {
                    Ok(None) => return,
                    other => other.ok().flatten(),
                };
                let _ = target.update(cx, |input, cx| match selected {
                    Some(value) => input.set(value, cx),
                    None => {
                        input.error = Some(strings::FOLDER_UNUSABLE);
                        cx.notify()
                    }
                });
            })
            .detach();
        },
    )
}

pub(crate) fn traverse(e: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
    if e.keystroke.key != "tab" {
        return false;
    }
    if e.keystroke.modifiers.shift {
        window.focus_prev(cx)
    } else {
        window.focus_next(cx)
    }
    cx.stop_propagation();
    window.prevent_default();
    true
}

impl Workbench {
    pub(crate) fn start_setup(&mut self, cx: &mut Context<Self>) {
        let v = &self.view;
        if v.mode != Mode::Normal || !matches!(v.status, State::Connected) {
            self.setup = None;
            return;
        }
        let Some(rpc) = v.rpc.as_ref() else {
            self.setup = None;
            return;
        };
        let welcome = v.chrome.welcoming;
        if !welcome
            && (!v.chrome.placing
                || self
                    .settings
                    .and_then(|h| h.read(cx).ok())
                    .is_some_and(|s| s.checking(cx)))
        {
            self.setup = None;
            return;
        }
        if self.setup.as_ref().is_some_and(|s| {
            let s = s.read(cx);
            s.epoch == v.epoch && s.placement.is_none() == welcome
        }) {
            return;
        }
        let setup = cx.new(|cx| Setup::new(rpc.clone(), v.epoch, welcome, cx));
        cx.subscribe(&setup, |this, _, finish: &Finish, _| {
            this.first_session = *finish == Finish::Asked;
        })
        .detach();
        self.setup = Some(setup);
        self.make_way_for_form();
    }

    /// Opens New session for the window whose tour just ended, once nothing else is in the way.
    pub(crate) fn open_first_session(&mut self, cx: &mut Context<Self>) {
        let chrome = &self.view.chrome;
        if !self.first_session || chrome.welcoming || chrome.placing || self.ticket.is_some() {
            return;
        }
        if self.assembly.visible() || !chrome.slug.is_empty() {
            self.first_session = false;
            return;
        }
        if self.form_open() || self.confirm.is_some() || self.switching.is_some() {
            return;
        }
        self.first_session = false;
        self.dismiss(cx);
        self.new_session(String::new(), cx);
    }
}

/// What came of the last key of the tour.
#[derive(Clone, Copy, PartialEq)]
enum Finish {
    Asked,
    Refused,
}
impl EventEmitter<Finish> for Setup {}

/// What GitHub said, with the accounts if it would list them.
type Checked = (
    v1::GitHubStatus,
    Option<v1::FirstRunServiceAccountsResponse>,
);

async fn check_github(rpc: Rpc) -> Result<Checked, Status> {
    let status = SettingsServiceClient::new(rpc.channel.clone())
        .git_hub_status(
            rpc.identity
                .request(v1::SettingsServiceGitHubStatusRequest {}),
        )
        .await
        .map(|reply| reply.into_inner().status.unwrap_or_default())
        .unwrap_or_else(|error| v1::GitHubStatus {
            check: error.message().into(),
            ..Default::default()
        });
    let accounts = if status.check == "valid" {
        FirstRunServiceClient::new(rpc.channel)
            .accounts(rpc.identity.request(v1::FirstRunServiceAccountsRequest {}))
            .await
            .ok()
            .map(tonic::Response::into_inner)
    } else {
        None
    };
    Ok((status, accounts))
}

pub struct Setup {
    rpc: Rpc,
    epoch: u64,
    pub(crate) focus: FocusHandle,
    pub(crate) stage: crate::forms::Stage,
    pub(crate) placement: Option<Entity<Placement>>,
    pub(crate) page: usize,
    started: Option<Instant>,
    root: Entity<Input>,
    /// The owners as text, for when GitHub hasn't listed the accounts.
    typed: Entity<Input>,
    owners: Owners,
    /// The field that Add another… opens.
    another: Entity<Input>,
    adding: bool,
    stack: Stack,
    thoughts: Entity<Input>,
    derived: String,
    github: Option<v1::GitHubStatus>,
    /// The latest check. Replies to older ones are dropped.
    asked: u64,
    /// An answer that came after the step was left. It can turn accounts on, so it waits
    /// until they are shown.
    late: Option<Checked>,
    copied: Option<Instant>,
    agents: Option<String>,
    loaded: bool,
    busy: bool,
    error: Option<String>,
    /// The logo, and the width in device pixels it was drawn for.
    logo: Option<(f32, Arc<RenderImage>)>,
}

/// The width and height of the logo.
const LOGO: (f32, f32) = (156., 40.);

impl Setup {
    fn new(rpc: Rpc, epoch: u64, welcome: bool, cx: &mut Context<Self>) -> Self {
        let placement = (!welcome).then(|| cx.new(|cx| Placement::new(rpc.clone(), false, cx)));
        let mut this = Self {
            rpc,
            epoch,
            focus: cx.focus_handle(),
            stage: Default::default(),
            placement,
            page: 0,
            started: Some(cx.background_executor().now()),
            root: text(strings::SESSIONS_FOLDER, String::new(), cx),
            typed: text(strings::ORG_NAME, String::new(), cx),
            owners: Default::default(),
            another: text(strings::ORG_NAME, String::new(), cx),
            adding: false,
            stack: Default::default(),
            thoughts: text(strings::USE_DEFAULT_FOLDER, String::new(), cx),
            derived: String::new(),
            github: None,
            asked: 0,
            late: None,
            copied: None,
            agents: None,
            loaded: false,
            busy: false,
            error: None,
            logo: None,
        };
        if welcome {
            this.read_settings(cx)
        }
        this
    }
    fn logo(&mut self, window: &Window, cx: &mut App) -> Option<Arc<RenderImage>> {
        let width = f32::from(pixels(window, LOGO.0)) * window.scale_factor();
        if self.logo.as_ref().is_none_or(|(drawn, _)| *drawn != width) {
            let image = Drawing::parse(include_str!("../assets/lockup.svg"))
                .ok()?
                .image(width)?;
            if let Some((_, old)) = self.logo.replace((width, image)) {
                cx.drop_image(old, None);
            }
        }
        self.logo.as_ref().map(|(_, image)| image.clone())
    }
    fn read_settings(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        request(cx, &self.rpc, load, |this, r, cx| {
            this.busy = false;
            match r {
                Err(e) => this.error = Some(e),
                Ok(settings) => {
                    this.loaded = true;
                    let root = first_root(&settings);
                    this.root.update(cx, |field, cx| field.set(root, cx));
                    this.typed
                        .update(cx, |field, cx| field.set(settings.orgs.join(", "), cx));
                    if let Some(thoughts) = settings.thoughts {
                        this.thoughts
                            .update(cx, |field, cx| field.set(thoughts.default_root, cx));
                    }
                }
            }
        });
    }
    fn login(&mut self, cx: &mut Context<Self>) {
        self.github = None;
        self.asked += 1;
        let asked = self.asked;
        request(cx, &self.rpc, check_github, move |this, checked, cx| {
            if let Ok(checked) = checked {
                this.replied(asked, checked, cx)
            }
        });
    }
    fn replied(&mut self, asked: u64, checked: Checked, cx: &mut Context<Self>) {
        if self.asked != asked {
            return;
        }
        if self.page == 2 {
            self.checked(checked, cx)
        } else {
            self.late = Some(checked)
        }
    }
    fn checked(&mut self, (status, accounts): Checked, cx: &mut Context<Self>) {
        let valid = status.check == "valid";
        self.github = Some(status);
        if let Some(reply) = accounts {
            let typed = orgs(self.typed.read(cx).text());
            self.owners.found(reply.accounts, typed);
        } else if let Some(names) = self.owners.lost() {
            self.typed
                .update(cx, |field, cx| field.set(names.join(", "), cx));
        }
        let now = cx.background_executor().now();
        self.stack.set(self.picture(valid), now);
        if self.page == 2 {
            self.started = Some(now);
        }
        cx.notify();
    }
    /// The names to stack. Without a list of accounts the samples stand in.
    fn picture(&self, valid: bool) -> Vec<(String, String)> {
        if self.owners.rows().is_some() {
            self.owners.picture()
        } else if valid {
            stack::samples()
        } else {
            Vec::new()
        }
    }
    fn restack(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let names = self.owners.picture();
        if cx.reduce_motion() {
            self.stack.set(names, now)
        } else {
            self.stack.show(names, now)
        }
        self.started = None;
        cx.notify();
    }
    /// Adds whatever is in the field that Add another… opens, and closes it.
    fn add_another(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.adding) {
            return;
        }
        let names = orgs(self.another.read(cx).text());
        self.another
            .update(cx, |field, cx| field.set(String::new(), cx));
        if !names.is_empty() {
            self.owners.add(names);
            self.restack(cx);
        }
        cx.notify();
    }
    fn runners(&mut self, cx: &mut Context<Self>) {
        self.agents = None;
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                let mut names = Vec::new();
                for runner in AssemblyServiceClient::new(rpc.channel)
                    .runners(rpc.identity.request(v1::AssemblyServiceRunnersRequest {}))
                    .await?
                    .into_inner()
                    .runners
                {
                    if runner.installed && !names.contains(&runner.label) {
                        names.push(runner.label)
                    }
                }
                Ok(names.join(", "))
            },
            |this, r, _| this.agents = Some(r.unwrap_or_default()),
        );
    }
    fn advance(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.loaded {
            self.read_settings(cx);
            return;
        }
        self.error = None;
        self.add_another(cx);
        self.stack.rest();
        if back {
            self.page = self.page.saturating_sub(1);
            self.started = None
        } else if self.page + 1 == scene::PAGES.len() {
            self.save(cx);
            return;
        } else {
            self.page += 1;
            self.started = Some(cx.background_executor().now())
        }
        match self.page {
            2 => {
                if let Some(checked) = self.late.take() {
                    self.checked(checked, cx)
                } else if self.github.is_none() {
                    self.login(cx)
                }
            }
            4 if self.agents.is_none() => self.runners(cx),
            5 => {
                let root = self.root.read(cx).text().to_owned();
                self.derived.clear();
                request(
                    cx,
                    &self.rpc,
                    |rpc| async move {
                        Ok(FirstRunServiceClient::new(rpc.channel)
                            .thoughts_default(
                                rpc.identity
                                    .request(v1::FirstRunServiceThoughtsDefaultRequest { root }),
                            )
                            .await?
                            .into_inner()
                            .thoughts)
                    },
                    |this, r, _| this.derived = r.unwrap_or_default(),
                )
            }
            _ => (),
        }
        cx.notify()
    }
    fn input(&self, cx: &App) -> v1::FirstRunInput {
        v1::FirstRunInput {
            orgs: self
                .owners
                .names()
                .unwrap_or_else(|| orgs(self.typed.read(cx).text())),
            root: self.root.read(cx).text().to_owned(),
            thoughts: self.thoughts.read(cx).text().to_owned(),
        }
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        let input = self.input(cx);
        self.busy = true;
        cx.emit(Finish::Asked);
        self.rpc.clone().dispatch(
            cx,
            |rpc| async move {
                FirstRunServiceClient::new(rpc.channel)
                    .save(
                        rpc.identity
                            .request(v1::FirstRunServiceSaveRequest { input: Some(input) }),
                    )
                    .await?;
                Ok(())
            },
            Self::saved,
        );
    }
    fn saved(&mut self, result: Result<(), Failure>, cx: &mut Context<Self>) {
        let Err(failure) = result else { return };
        self.busy = false;
        self.error = Some(failure.message().to_owned());
        // A dropped connection may have saved, so only a clear answer counts as a refusal.
        if matches!(&failure, Failure::Service(s) if s.code() != tonic::Code::Unavailable) {
            cx.emit(Finish::Refused);
        }
        cx.notify();
    }
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if traverse(e, window, cx) {
            return;
        }
        if e.keystroke.key == "escape" {
            if let Some(p) = &self.placement {
                p.update(cx, |p, cx| p.leave(cx))
            } else if std::mem::take(&mut self.adding) {
                self.another
                    .update(cx, |field, cx| field.set(String::new(), cx));
                self.focus.focus(window, cx);
                cx.notify()
            } else if self.page > 0 {
                self.advance(true, cx)
            }
        } else if e.keystroke.key == "enter" && self.another.read(cx).focus.is_focused(window) {
            self.add_another(cx);
            self.focus.focus(window, cx)
        } else if self.placement.is_none()
            && self.focus.is_focused(window)
            && e.keystroke.key == "enter"
            && !e.is_held
        {
            self.advance(false, cx)
        } else if e.keystroke.key != "enter" {
            // A field takes its text only from keys that nothing has stopped.
            return;
        }
        cx.stop_propagation()
    }
    fn accounts(&self, options: Div, cx: &mut Context<Self>) -> Div {
        let Some(status) = &self.github else {
            return options.child(strings::CHECKING_GITHUB);
        };
        let check = Control::button("login", strings::CHECK_AGAIN, Button::Neutral)
            .on_activate(cx.listener(|this, _, _, cx| this.login(cx)));
        if status.check != "valid" {
            let (title, hint, command) = strings::setup_github(status, &self.rpc.machine);
            return options.child(
                notice(title, hint)
                    .debug_selector(|| "github-notice".into())
                    .child(
                        column()
                            .gap(units(12.))
                            .mt(units(10.))
                            .pl(units(ICON_SIZE + NAV_GAP))
                            .children(command.map(|command| self.command(command, cx)))
                            .child(row().child(check)),
                    ),
            );
        }
        let signed = strings::signed_in_to_github(&status.login);
        let Some(rows) = self.owners.rows() else {
            return options
                .child(
                    row()
                        .w_full()
                        .child(div().flex_1().min_w_0().whitespace_normal().child(signed))
                        .child(check),
                )
                .child("GitHub organisations or personal accounts")
                .child(row().child(self.typed.clone()))
                .child(
                    small()
                        .child("Separate names with commas. You can add them later in Settings."),
                );
        };
        let add = if self.adding {
            row().w_full().child(self.another.clone()).child(
                Control::button("owner-add", strings::prefs::ADD, Button::Neutral).on_activate(
                    cx.listener(|this, _, window, cx| {
                        this.add_another(cx);
                        this.focus.focus(window, cx)
                    }),
                ),
            )
        } else {
            row()
                .w_full()
                .child(
                    Control::button("owner-another", strings::ADD_ANOTHER, Button::Neutral)
                        .on_activate(cx.listener(|this, _, window, cx| {
                            this.adding = true;
                            this.another.read(cx).focus.clone().focus(window, cx);
                            cx.notify()
                        })),
                )
                .child(div().flex_1())
                .child(small().min_w_0().truncate().child(signed))
        };
        options
            .children(rows.into_iter().enumerate().map(|(i, owner)| {
                let (name, on) = (owner.name.clone(), owner.on);
                account(i, owner).on_activate(cx.listener(move |this, _, _, cx| {
                    this.owners.choose(&name, !on);
                    this.restack(cx)
                }))
            }))
            .child(add)
    }
    fn command(&self, command: &'static str, cx: &mut Context<Self>) -> Div {
        let copy = Control::feedback(
            "copy-command",
            strings::COPY,
            strings::COPIED,
            self.copied.is_some(),
        )
        .on_activate(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(command.into()));
            let token = Some(cx.background_executor().now());
            this.copied = token;
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ui::FEEDBACK_DURATION).await;
                let _ = this.update(cx, |this, cx| {
                    if this.copied == token {
                        this.copied = None;
                        cx.notify()
                    }
                });
            })
            .detach()
        }));
        row()
            .w_full()
            .child(
                mono(LABEL.apply(div()))
                    .flex_1()
                    .min_w_0()
                    .bg(rgb(WELL))
                    .rounded(units(2.))
                    .px(units(11.))
                    .py(units(7.))
                    .child(command),
            )
            .child(copy)
    }
    fn options(&self, cx: &mut Context<Self>) -> Div {
        let options = column().w_full().gap(units(12.)).mt(units(18.));
        let check = || {
            Control::button("runners", strings::CHECK_AGAIN, Button::Neutral)
                .on_activate(cx.listener(|this, _, _, cx| this.runners(cx)))
        };
        match self.page {
            2 => self.accounts(options, cx),
            3 => options
                .child(strings::SESSIONS_FOLDER)
                .child(folder(self.rpc.machine.here(), &self.root)),
            4 if self.agents.as_deref() == Some("") => options.child(
                notice(strings::NO_AGENTS.into(), strings::NO_AGENTS_HINT.into())
                    .debug_selector(|| "no-agents".into())
                    .child(
                        row()
                            .mt(units(8.))
                            .pl(units(ICON_SIZE + NAV_GAP))
                            .child(check()),
                    ),
            ),
            4 => {
                let label = match self.agents.as_deref() {
                    None => "Checking coding agents…".to_owned(),
                    Some(names) => format!("Installed · {names}"),
                };
                options.child(
                    row()
                        .w_full()
                        .child(div().flex_1().min_w_0().whitespace_normal().child(label))
                        .child(check()),
                )
            }
            5 => options
                .child(strings::THOUGHTS_FOLDER)
                .child(folder(self.rpc.machine.here(), &self.thoughts))
                .when(!self.derived.is_empty(), |d| {
                    d.child(small().child(format!("Leave empty to use {}", self.derived)))
                })
                .child(small().child("You can share thoughts with your team later in Settings.")),
            _ => options,
        }
    }
}

/// Something missing, and what to do about it. The keys go under it.
fn notice(title: String, hint: String) -> Div {
    column().w_full().child(
        row()
            .w_full()
            .items_start()
            .gap(units(NAV_GAP))
            .child(icon(Icon::Warning, GOLD).mt(units(1.)))
            .child(
                column()
                    .flex_1()
                    .child(title)
                    .child(secondary().child(hint)),
            ),
    )
}

fn account(index: usize, owner: Owner) -> Control {
    let (fill, edge) = if owner.on {
        ((rgb(SELECTION), rgb(SELECTION)), BLUE)
    } else {
        ((rgb(HOVER), rgb(RAISED)), FOOTER)
    };
    let face = PROSE
        .apply(row())
        .h(units(44.))
        .px(units(14.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(owner.name.clone()),
        )
        .children(
            owner
                .repositories
                .map(|n| secondary().flex_none().child(strings::repositories(n))),
        );
    Control::raised(("owner", index), owner.name, face, fill, edge)
        .content(|el| el.aria_toggled(owner.on.into()))
}

fn first_root(settings: &v1::SettingsView) -> String {
    if settings.root.is_empty()
        || (settings.root == "~/work" && !settings.pinned.as_ref().is_some_and(|p| p.root))
    {
        "~/qrouton".to_owned()
    } else {
        settings.root.clone()
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(placement) = &self.placement {
            let panel = crate::ui::dialog(
                column(),
                "setup",
                strings::MOVE_DOCUMENTS,
                crate::ui::Edge::Crust,
                scale(window),
            )
            .bg(rgb(RAISED))
            .p(units(DIALOG_PAD))
            .rounded(units(RADIUS))
            .child(placement.clone());
            return self
                .stage
                .cover(panel, 480., &self.focus, window, cx)
                .on_key_down(cx.listener(Self::key))
                .into_any_element();
        }
        let view = window.viewport_size();
        let (width, height) = (
            view.width / pixels(window, 1.),
            view.height / pixels(window, 1.),
        );
        let narrow = width < 790.;
        let base = crate::ui::dialog(
            crate::ui::scrim().flex_col(),
            "setup",
            strings::WELCOME,
            crate::ui::Edge::Bare,
            1.,
        )
        .track_focus(&self.focus)
        .items_center()
        .on_key_down(cx.listener(Self::key));
        let (head, body) = scene::PAGES[self.page];
        let marks = row().flex_none().children((0..scene::PAGES.len()).map(|i| {
            let style = if i == self.page { PRIMARY } else { STANDARD };
            div()
                .w(units(16.))
                .h(units(9.))
                .bg(rgb(style.face))
                .border_b(units(4.))
                .border_color(rgb(style.edge))
        }));
        let next = if self.busy {
            "Please wait…"
        } else if !self.loaded {
            strings::RETRY
        } else if self.page + 1 == scene::PAGES.len() {
            strings::FIRST_SESSION
        } else {
            strings::NEXT
        };
        let button = Control::button("setup-next", next, Button::Primary).size(KeySize::Form);
        // The keys go under the marks when a narrow window has no room beside them.
        let footer = row()
            .flex_none()
            .flex_wrap()
            .gap_y(units(12.))
            .py(units(18.))
            .child(marks)
            .child(
                row()
                    .flex_none()
                    .ml_auto()
                    .when(self.page > 0, |d| {
                        d.child(
                            Control::button("setup-back", strings::BACK, Button::Neutral)
                                .size(KeySize::Form)
                                .on_activate(cx.listener(|this, _, _, cx| this.advance(true, cx))),
                        )
                    })
                    .child(if self.busy {
                        button.busy()
                    } else {
                        button.on_activate(cx.listener(|this, _, _, cx| this.advance(false, cx)))
                    }),
            );
        let logo = (self.page == 0).then(|| self.logo(window, cx)).flatten();
        let story = self.page < 2;
        let mut panel = column()
            .w(units(920.))
            .h(units(600.))
            .max_w_full()
            .max_h_full()
            .overflow_hidden()
            .bg(rgb(CHROME))
            .rounded(units(10.))
            .px(units(8.))
            .pt(units(8.))
            .pb(units(14.));
        let details = column()
            .flex_1()
            .px(units(if narrow { 18. } else { 40. }))
            .child(
                column()
                    .flex_1()
                    .id("tour-scroll")
                    .overflow_y_scroll()
                    .pt(units(match story {
                        true if height < scene::SHORT => 12.,
                        true => 24.,
                        false => 36.,
                    }))
                    .gap(units(11.))
                    .when(self.page == 0, |d| {
                        d.child(
                            div()
                                .id("wordmark")
                                .role(gpui::Role::Image)
                                .aria_label("qrouton")
                                .flex_none()
                                .w(units(LOGO.0))
                                .h(units(LOGO.1))
                                .mb(units(6.))
                                .children(logo.map(|image| gpui::img(image).size_full())),
                        )
                    })
                    .child(tight(title()).child(head))
                    .child(PROSE.apply(div()).max_w(units(640.)).child(body))
                    .child(self.options(cx)),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(div().text_color(rgb(DANGER_ON_KEY)).child(e))
            })
            .child(footer);
        let content = crate::ui::raised_panel().flex_1();
        if narrow || height < 490. {
            panel = panel.child(content.child(details))
        } else {
            let now = cx.background_executor().now();
            let end = scene::ENDS[self.page];
            let t = match self.started {
                Some(start) if !cx.reduce_motion() => {
                    now.saturating_duration_since(start).as_secs_f32() * 1000.
                }
                _ => end,
            };
            if t < end || self.page == 2 && self.stack.moving(now) {
                window.request_animation_frame()
            }
            let stage = scene::stage(self.page, t.min(end), (width, height), &self.stack, now);
            panel = panel.child(if story {
                content.child(stage).child(details)
            } else {
                content.flex_row().child(details).child(stage)
            })
        }
        base.child(panel).into_any_element()
    }
}

#[cfg(test)]
impl Setup {
    pub(crate) fn sample(rpc: Rpc, page: usize, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(rpc, 0, true, cx);
        this.busy = false;
        this.loaded = true;
        this.page = page;
        this.checked(signed_in(true), cx);
        this.started = None;
        this
    }

    /// The third step as each kind of answer from GitHub leaves it.
    pub(crate) fn sample_github(
        rpc: Rpc,
        state: &str,
        check: &str,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::sample(rpc, 2, cx);
        let status = v1::GitHubStatus {
            state: state.into(),
            check: check.into(),
            login: "harbour-dev".into(),
            ..Default::default()
        };
        this.checked((status, None), cx);
        this.started = None;
        this
    }

    /// A step, `ms` into its scene.
    pub(crate) fn sample_landing(rpc: Rpc, page: usize, ms: u64, cx: &mut Context<Self>) -> Self {
        let mut this = Self::sample(rpc, page, cx);
        cx.set_reduce_motion(false);
        let now = cx.background_executor().now();
        this.started = now.checked_sub(std::time::Duration::from_millis(ms));
        this
    }

    pub(crate) fn sample_without_agents(rpc: Rpc, cx: &mut Context<Self>) -> Self {
        let mut this = Self::sample(rpc, 4, cx);
        this.agents = Some(String::new());
        this
    }

    pub(crate) fn sample_move(rpc: Rpc, moved: bool, cx: &mut Context<Self>) -> Self {
        let this = Self::new(rpc, 0, false, cx);
        this.placement.as_ref().unwrap().update(cx, |placement, _| {
            placement.sample(2);
            if moved {
                placement.sample_left()
            }
        });
        this
    }
}

#[cfg(test)]
fn signed_in(listed: bool) -> Checked {
    let account = |name: &str, repositories, names: &[&str]| v1::FirstRunAccount {
        name: name.into(),
        repositories,
        names: names.iter().map(|name| name.to_string()).collect(),
    };
    let accounts = vec![
        account("harbour", 42, &scene::REPOS[..4]),
        account("harbour-dev", 17, &scene::REPOS[4..]),
    ];
    let status = v1::GitHubStatus {
        state: "cli".into(),
        check: "valid".into(),
        login: "harbour-dev".into(),
        ..Default::default()
    };
    let reply = v1::FirstRunServiceAccountsResponse {
        login: "harbour-dev".into(),
        accounts,
    };
    (status, listed.then_some(reply))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::tests::Bench;
    use gpui::{TestAppContext, VisualTestContext};

    /// The tour, on its third step, in a window with no session showing.
    fn tour(cx: &mut TestAppContext) -> (Bench, Entity<Setup>, &mut VisualTestContext) {
        let (bench, cx) = Bench::open(cx);
        bench.change(cx, |view| {
            view.chrome.slug.clear();
            view.chrome.welcoming = true;
        });
        let setup = bench.root.read_with(cx, |w, _| w.setup.clone().unwrap());
        setup.update(cx, |s, cx| {
            s.busy = false;
            s.loaded = true;
            s.page = 2;
            cx.notify()
        });
        (bench, setup, cx)
    }
    fn answer(setup: &Entity<Setup>, checked: Checked, cx: &mut VisualTestContext) {
        setup.update(cx, |s, cx| s.checked(checked, cx));
    }
    fn saves(setup: &Entity<Setup>, cx: &mut VisualTestContext) -> Vec<String> {
        setup.read_with(cx, |s, cx| s.input(cx).orgs)
    }
    fn press(bench: &Bench, id: &'static str, cx: &mut VisualTestContext) {
        bench.draw(cx);
        let at = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(at, Default::default());
        bench.draw(cx);
    }

    // Catches an account the user turned off coming back or being saved anyway, and a field
    // in the tour that ignores typing.
    #[gpui::test]
    fn an_account_turned_off_stays_off_and_is_not_saved(cx: &mut TestAppContext) {
        let (bench, setup, cx) = tour(cx);
        answer(&setup, signed_in(true), cx);
        assert_eq!(saves(&setup, cx), ["harbour", "harbour-dev"]);
        press(&bench, "owner-0", cx);
        assert_eq!(saves(&setup, cx), ["harbour-dev"]);
        for back in [true, false] {
            setup.update(cx, |s, cx| s.advance(back, cx));
        }
        assert_eq!(saves(&setup, cx), ["harbour-dev"]);
        setup.update(cx, |s, cx| s.login(cx));
        answer(&setup, signed_in(true), cx);
        assert_eq!(saves(&setup, cx), ["harbour-dev"]);
        for listed in [false, true] {
            answer(&setup, signed_in(listed), cx);
            assert_eq!(saves(&setup, cx), ["harbour-dev"], "{listed}");
        }

        press(&bench, "owner-another", cx);
        cx.simulate_input("elsewhere");
        setup.update(cx, |s, cx| s.advance(false, cx));
        assert_eq!(saves(&setup, cx), ["harbour-dev", "elsewhere"]);
    }

    // Catches owners saved that nobody saw, because GitHub answered after the step was left.
    #[gpui::test]
    fn a_late_answer_waits_until_the_step_is_shown_again(cx: &mut TestAppContext) {
        for back in [false, true] {
            let (bench, setup, cx) = tour(cx);
            // Leaves the step during a check, and lets the answer come after.
            let leave = |name: &str, want: &[&str], cx: &mut VisualTestContext| {
                let asked = setup.update(cx, |s, cx| {
                    s.github = None;
                    s.asked += 1;
                    s.advance(back, cx);
                    s.asked
                });
                assert_eq!(saves(&setup, cx), want, "before the answer");
                let (status, mut reply) = signed_in(true);
                reply.as_mut().unwrap().accounts[0].name = name.into();
                setup.update(cx, |s, cx| s.replied(asked, (status, reply), cx));
                assert_eq!(saves(&setup, cx), want, "after the answer");
            };
            let come_back = |cx: &mut VisualTestContext| {
                setup.update(cx, |s, cx| s.advance(!back, cx));
                bench.draw(cx);
                assert!(cx.debug_bounds("owner-0").is_some());
            };

            leave("harbour", &[], cx);
            come_back(cx);
            assert_eq!(saves(&setup, cx), ["harbour", "harbour-dev"]);

            press(&bench, "owner-0", cx);
            leave("harbour", &["harbour-dev"], cx);
            come_back(cx);
            assert_eq!(saves(&setup, cx), ["harbour-dev"]);

            leave("new", &["harbour-dev"], cx);
            come_back(cx);
            assert_eq!(saves(&setup, cx), ["new", "harbour-dev"]);
        }
    }

    // Catches a saved owner that GitHub didn't list being dropped, or an unsaved one turned on.
    #[gpui::test]
    fn saved_owners_decide_which_accounts_are_on(cx: &mut TestAppContext) {
        let (_bench, setup, cx) = tour(cx);
        setup.update(cx, |s, cx| {
            s.typed
                .update(cx, |field, cx| field.set("Harbour, hidden".into(), cx))
        });
        answer(&setup, signed_in(true), cx);
        assert_eq!(saves(&setup, cx), ["harbour", "hidden"]);
        let rows = setup.read_with(cx, |s, _| s.owners.rows().unwrap());
        assert_eq!(rows[2].repositories, None);
    }

    // Catches a daemon that can't list accounts losing the names already typed.
    #[gpui::test]
    fn a_failed_or_older_accounts_call_keeps_the_typed_owners(cx: &mut TestAppContext) {
        let (bench, setup, cx) = tour(cx);
        setup.update(cx, |s, cx| {
            s.typed
                .update(cx, |field, cx| field.set("one, two".into(), cx))
        });
        let mut signed_out = signed_in(false);
        signed_out.0.check.clear();
        signed_out.0.state = "signed-out".into();
        for checked in [signed_in(false), signed_out, signed_in(false)] {
            let notice = checked.0.check.is_empty();
            answer(&setup, checked, cx);
            bench.draw(cx);
            assert_eq!(saves(&setup, cx), ["one", "two"]);
            assert_eq!(cx.debug_bounds("github-notice").is_some(), notice);
            assert!(cx.debug_bounds("owner-0").is_none());
        }
    }

    // Catches New session not opening after the tour, opening twice, or opening over what
    // should come first.
    #[gpui::test]
    fn the_last_key_opens_new_session_once(cx: &mut TestAppContext) {
        let (bench, setup, cx) = tour(cx);
        let drafting =
            |cx: &mut VisualTestContext| bench.root.read_with(cx, |w, cx| w.assembly.drafting(cx));
        let finish = |cx: &mut VisualTestContext| {
            bench.change(cx, |view| {
                view.chrome.slug.clear();
                view.chrome.welcoming = true;
            });
            let setup = bench.root.read_with(cx, |w, _| w.setup.clone().unwrap());
            setup.update(cx, |s, cx| {
                s.busy = false;
                s.loaded = true;
                s.page = 5;
                s.advance(false, cx)
            });
            cx.run_until_parked();
            setup
        };
        let close = |cx: &mut VisualTestContext| {
            bench.root.update(cx, |w, cx| {
                w.assembly = Default::default();
                cx.notify()
            });
            bench.draw(cx);
        };
        drop(setup);

        finish(cx);
        assert!(!drafting(cx));
        bench.change(cx, |view| view.chrome.welcoming = false);
        assert!(drafting(cx));
        close(cx);
        bench.change(cx, |view| view.selection += 1);
        assert!(!drafting(cx), "it opened again");

        finish(cx);
        bench.change(cx, |view| view.status = State::Error("gone".into()));
        bench.change(cx, |view| {
            view.status = State::Connected;
            view.instance = "replaced".into();
            view.chrome.welcoming = false;
        });
        assert!(drafting(cx), "a replaced daemon forgot the request");
        close(cx);

        let setup = finish(cx);
        let refused = Failure::Service(Status::invalid_argument("no"));
        setup.update(cx, |s, cx| s.saved(Err(refused), cx));
        drop(setup);
        bench.change(cx, |view| view.chrome.welcoming = false);
        assert!(!drafting(cx), "a failed save opened it");

        finish(cx);
        bench.change(cx, |view| {
            view.chrome.welcoming = false;
            view.chrome.placing = true;
        });
        assert!(!drafting(cx), "it covered a document move");
        bench.change(cx, |view| view.chrome.placing = false);
        assert!(drafting(cx));
        close(cx);

        finish(cx);
        bench
            .root
            .update(cx, |w, _| w.ticket = Some("LIN-1".into()));
        bench.change(cx, |view| view.chrome.welcoming = false);
        assert!(drafting(cx));
        close(cx);
        bench.change(cx, |view| view.selection += 1);
        assert!(!drafting(cx), "a ticket left a second form waiting");

        finish(cx);
        bench.change(cx, |view| {
            view.chrome.welcoming = false;
            view.chrome.slug = "first".into();
        });
        bench.change(cx, |view| view.chrome.slug.clear());
        assert!(!drafting(cx), "it opened after a session was showing");
    }
    #[test]
    fn first_run_keeps_custom_and_pinned_roots_and_allows_no_github_owners() {
        let mut s = v1::SettingsView {
            root: "~/work".into(),
            ..Default::default()
        };
        assert_eq!(first_root(&s), "~/qrouton");
        s.pinned = Some(v1::SettingsPinned {
            root: true,
            orgs: false,
        });
        assert_eq!(first_root(&s), "~/work");
        s.root = "~/projects".into();
        s.pinned = None;
        assert_eq!(first_root(&s), "~/projects");
        assert!(orgs(" , ").is_empty());
    }
}
