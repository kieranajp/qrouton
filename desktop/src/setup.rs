use crate::strings;
mod placement;
mod scene;
pub use crate::text_input::Input;
pub(crate) use placement::Placement;

use crate::{
    machine::Here,
    session::{Mode, Rpc, State},
    theme::*,
    ui::{Button, Control, KeySize},
    window::Workbench,
};
use gpui::{
    App, Context, Div, Entity, FocusHandle, KeyDownEvent, PathPromptOptions, Window, div,
    prelude::*, rgb,
};
use qrouton_rpc::v1::{
    self, assembly_service_client::AssemblyServiceClient,
    first_run_service_client::FirstRunServiceClient,
    settings_service_client::SettingsServiceClient,
};
use std::time::Instant;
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
                        input.error = Some("Couldn’t use this folder. Enter a UTF-8 path.");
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
        self.setup = Some(cx.new(|cx| Setup::new(rpc.clone(), v.epoch, welcome, cx)));
        self.make_way_for_form();
    }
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
    owners: Entity<Input>,
    thoughts: Entity<Input>,
    derived: String,
    github: Option<String>,
    agents: Option<String>,
    loaded: bool,
    busy: bool,
    error: Option<String>,
}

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
            started: Some(Instant::now()),
            root: text(strings::SESSIONS_FOLDER, String::new(), cx),
            owners: text(strings::ORG_NAME, String::new(), cx),
            thoughts: text(strings::USE_DEFAULT_FOLDER, String::new(), cx),
            derived: String::new(),
            github: None,
            agents: None,
            loaded: false,
            busy: false,
            error: None,
        };
        if welcome {
            this.read_settings(cx)
        }
        this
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
                    this.owners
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
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                Ok(FirstRunServiceClient::new(rpc.channel)
                    .login(rpc.identity.request(v1::FirstRunServiceLoginRequest {}))
                    .await?
                    .into_inner()
                    .login)
            },
            |this, r, _| this.github = Some(r.unwrap_or_default()),
        );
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
        if back {
            self.page = self.page.saturating_sub(1);
            self.started = None
        } else if self.page + 1 == scene::PAGES.len() {
            self.save(cx);
            return;
        } else {
            self.page += 1;
            self.started = Some(Instant::now())
        }
        match self.page {
            2 if self.github.is_none() => self.login(cx),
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
    fn save(&mut self, cx: &mut Context<Self>) {
        let input = v1::FirstRunInput {
            orgs: orgs(self.owners.read(cx).text()),
            root: self.root.read(cx).text().to_owned(),
            thoughts: self.thoughts.read(cx).text().to_owned(),
        };
        self.busy = true;
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                FirstRunServiceClient::new(rpc.channel)
                    .save(
                        rpc.identity
                            .request(v1::FirstRunServiceSaveRequest { input: Some(input) }),
                    )
                    .await?;
                Ok(())
            },
            |this, r, _| {
                if let Err(e) = r {
                    this.busy = false;
                    this.error = Some(e)
                }
            },
        );
    }
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if traverse(e, window, cx) {
            return;
        }
        if e.keystroke.key == "escape" {
            if let Some(p) = &self.placement {
                p.update(cx, |p, cx| p.leave(cx))
            } else if self.page > 0 {
                self.advance(true, cx)
            }
        } else if self.placement.is_none()
            && self.focus.is_focused(window)
            && e.keystroke.key == "enter"
            && !e.is_held
        {
            self.advance(false, cx)
        }
        cx.stop_propagation()
    }
    fn options(&self, cx: &mut Context<Self>) -> Div {
        let options = column().w_full().gap(units(12.)).mt(units(18.));
        let check = || {
            Control::button("runners", strings::CHECK_AGAIN, Button::Neutral)
                .on_activate(cx.listener(|this, _, _, cx| this.runners(cx)))
        };
        match self.page {
            2 => {
                let label = match self.github.as_deref() {
                    None => strings::CHECKING_GITHUB.to_owned(),
                    Some("") => "Signed out of GitHub. You can connect later.".to_owned(),
                    Some(login) => format!("Signed in to GitHub as {login}"),
                };
                options
                    .child(
                        row()
                            .w_full()
                            .child(div().flex_1().min_w_0().whitespace_normal().child(label))
                            .child(
                                Control::button("login", strings::CHECK_AGAIN, Button::Neutral)
                                    .on_activate(cx.listener(|this, _, _, cx| this.login(cx))),
                            ),
                    )
                    .child("GitHub organisations or personal accounts")
                    .child(row().child(self.owners.clone()))
                    .child(
                        small().child(
                            "Separate names with commas. You can add them later in Settings.",
                        ),
                    )
            }
            3 => options
                .child(strings::SESSIONS_FOLDER)
                .child(folder(self.rpc.machine.here(), &self.root)),
            4 if self.agents.as_deref() == Some("") => options.child(
                row()
                    .w_full()
                    .items_start()
                    .gap(units(NAV_GAP))
                    .debug_selector(|| "no-agents".into())
                    .child(icon(Icon::Warning, GOLD).mt(units(1.)))
                    .child(
                        column()
                            .flex_1()
                            .child(strings::NO_AGENTS)
                            .child(secondary().child(strings::NO_AGENTS_HINT))
                            .child(row().mt(units(8.)).child(check())),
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
        let narrow = window.viewport_size().width < pixels(window, 790.);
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
        let marks = row().flex_1().children((0..scene::PAGES.len()).map(|i| {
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
            "Finish setup"
        } else {
            strings::NEXT
        };
        let button = Control::button("setup-next", next, Button::Primary).size(KeySize::Form);
        let footer = row()
            .flex_none()
            .py(units(18.))
            .child(marks)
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
            });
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
                    .pt(units(if story { 24. } else { 36. }))
                    .gap(units(11.))
                    .when(self.page == 0, |d| {
                        d.child(
                            row()
                                .gap(units(12.))
                                .mb(units(6.))
                                .child(mark_at(36.))
                                .child(heading(Metrics(36., 40.)).child("qrouton")),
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
        if narrow || window.viewport_size().height < pixels(window, 460.) {
            panel = panel.child(content.child(details))
        } else {
            let stage = scene::stage(self.page, self.started, window, cx);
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
        this.github = Some("harbour-dev".into());
        this.owners
            .update(cx, |field, cx| field.set("harbour".into(), cx));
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
mod tests {
    use super::*;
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
