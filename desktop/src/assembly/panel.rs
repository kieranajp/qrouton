use super::*;
use crate::strings;
use crate::ui;
use crate::{
    picker::id,
    theme::*,
    ui::{Action, Button, Control, KeySize, Tip as _},
};
use gpui::{Animation, AnimationExt, Div, FontWeight, div, rgb};

mod form;
mod progress;
mod shelf;

fn symbol(
    key: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    shape: Icon,
) -> Control {
    let label = label.into();
    Control::feature(key, label.clone()).content(|el| {
        el.px_0()
            .size(units(24.))
            .tip(label)
            .child(icon(shape, DIM).size(units(14.)))
    })
}

fn dropdown(key: impl Into<gpui::ElementId>, name: String, caption: Div, open: bool) -> Control {
    Control::feature(key, name.clone())
        .latched(open)
        .content(|el| {
            el.min_w_0()
                .px_0()
                .gap(units(3.))
                .tip(name)
                .child(caption.truncate())
                .child(icon(Icon::Down, DIM).size(units(13.)))
        })
}

fn bind(
    cx: &mut Context<Dialog>,
    control: Control,
    apply: impl Fn(&mut Dialog, &mut Context<Dialog>) + 'static,
) -> Action {
    control.on_activate(cx.listener(move |this, _, _, cx| {
        if this.busy.is_none() {
            apply(this, cx);
            cx.notify();
        }
    }))
}

fn button(
    cx: &mut Context<Dialog>,
    key: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    apply: impl Fn(&mut Dialog, &mut Context<Dialog>) + 'static,
) -> Action {
    bind(
        cx,
        Control::button(key, label, Button::Neutral).size(KeySize::Small),
        apply,
    )
}

fn title(text: &str) -> Div {
    tight(heading(Metrics(27., 32.))).child(text.to_owned())
}

fn repo_name(name: &str) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_color(rgb(BRIGHT))
        .font_weight(FontWeight::MEDIUM)
        .child(name.to_owned())
}

type ControlAction = (Control, Box<dyn Fn(&mut Dialog, &mut Context<Dialog>)>);

pub(super) struct Movement {
    before: HashMap<String, usize>,
    picked: usize,
    changed: String,
    generation: u64,
}

impl Dialog {
    fn reveal_field(&self, window: &Window, cx: &gpui::App) {
        if window.viewport_size().width < pixels(window, 790.)
            && self.search.read(cx).focus.is_focused(window)
        {
            self.body_scroll.scroll_to_item(1);
        } else if self.name.read(cx).focus.is_focused(window) || self.agent_focus.is_focused(window)
        {
            self.body_scroll.set_offset(Default::default());
        }
    }

    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.search.read(cx).focus.is_focused(window);
        let key = event.keystroke.key.as_str();
        if self.menu.is_some() {
            if key == "escape" || key == "tab" {
                self.dismiss_menu(cx);
            } else if matches!(self.menu, Some(Menu::Issue(_)))
                && self.issue_search.read(cx).focus.is_focused(window)
                && !matches!(key, "up" | "down" | "home" | "end")
            {
                if key != "enter" || event.is_held {
                    return;
                }
                if let Some(id) = self.issue_repos(cx).into_iter().next() {
                    self.choose_issue(id, cx);
                }
            } else if !self.menu_focus.navigate(&event.keystroke, window, cx) {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match key {
            "tab" => {
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx)
                } else {
                    window.focus_next(cx)
                }
                self.focus = window.focused(cx);
            }
            "escape" if !event.is_held => {
                if !self.query.is_empty() {
                    self.clear_query(cx);
                } else if self.source != Source::Name && self.name.read(cx).focus.is_focused(window)
                {
                    self.choose_source(Source::Name, cx);
                } else {
                    self.close(cx);
                }
            }
            "up" | "down" if search => {
                let len = self.candidates().len();
                if len == 0 {
                    return;
                }
                let next = match self.highlighted {
                    Some(i) if key == "up" => i.saturating_sub(1),
                    Some(i) => (i + 1).min(len - 1),
                    None => 0,
                };
                self.highlighted = Some(next);
                self.scroll.scroll_to_item(
                    next + usize::from(self.show_tray()) * (self.repos.input.repos.len() + 1),
                );
            }
            "enter" if !event.is_held && self.busy.is_none() => {
                if search
                    && !self.query.trim().is_empty()
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.platform
                {
                    if let Some(id) = self.highlight() {
                        self.toggle(id, cx);
                        self.search.update(cx, |input, cx| input.select_all(cx));
                    }
                } else if self.name.read(cx).focus.is_focused(window)
                    && self.ticket.is_empty()
                    && (self.source != Source::Name || self.suggest_ticket(cx))
                {
                    self.resolve(cx);
                } else if self.name.read(cx).focus.is_focused(window)
                    || search
                    || self.branch.read(cx).focus.is_focused(window)
                    || event.keystroke.modifiers.control
                    || event.keystroke.modifiers.platform
                {
                    self.next(cx);
                } else {
                    return;
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn clear_query(&mut self, cx: &mut Context<Self>) {
        self.search
            .update(cx, |field, cx| field.set(String::new(), cx));
        self.focus = Some(self.search.read(cx).focus.clone());
    }

    fn candidates(&self) -> Vec<String> {
        self.repos.candidates(&self.query, self.picker.is_some())
    }

    pub(super) fn highlight(&self) -> Option<String> {
        self.candidates().get(self.highlighted?).cloned()
    }
    pub(super) fn restore_highlight(&mut self, current: Option<String>) {
        self.movement = None;
        if let Some(id) = current {
            self.highlighted = self.candidates().iter().position(|v| v == &id);
            if let Some(i) = self.highlighted
                && !self.query.is_empty()
            {
                self.scroll.scroll_to_item(i);
            }
        }
    }

    fn show_tray(&self) -> bool {
        self.picker.is_none() && self.query.trim().is_empty() && !self.repos.input.repos.is_empty()
    }

    pub(super) fn open_menu(&mut self, menu: Menu) {
        self.menu = Some(menu);
        self.menu_scroll.set_offset(Default::default());
        self.focus = Some(self.first_item.clone());
    }

    pub(super) fn dismiss_menu(&mut self, cx: &gpui::App) {
        self.focus = match self.menu.take() {
            Some(Menu::Owners) => Some(self.owners_focus.clone()),
            Some(Menu::Runners) => Some(self.agent_focus.clone()),
            Some(Menu::Issue(origin)) => Some(origin),
            Some(Menu::Bases(id, ..)) => self
                .base_focus
                .borrow()
                .get(&id)
                .cloned()
                .or_else(|| Some(self.search.read(cx).focus.clone())),
            None => None,
        };
    }

    fn popup(
        &self,
        key: ui::MenuKey,
        cx: &mut Context<Self>,
        items: Vec<ControlAction>,
    ) -> impl IntoElement + use<> {
        let mut menu = column().flex_none();
        if items.is_empty() {
            menu = menu.child(small().child(match self.menu {
                Some(Menu::Bases(_, None)) => strings::FINDING_BRANCHES,
                Some(Menu::Issue(_)) if self.repos.available.is_empty() => strings::NO_REPOS,
                Some(Menu::Issue(_)) => strings::NO_MATCHES,
                _ => strings::NO_BRANCHES,
            }));
        }
        for (i, (mut control, activate)) in items.into_iter().enumerate() {
            if i == 0 {
                control = control.track(&self.first_item);
            }
            menu = menu.child(
                bind(cx, control.menu_focus(&self.menu_focus), activate).reveal(&self.menu_scroll),
            );
        }
        let owner = cx.weak_entity();
        let scroll = self.menu_scroll.clone();
        let issue = matches!(self.menu, Some(Menu::Issue(_)));
        let search = (issue && self.searches_issues()).then(|| self.issue_search.clone());
        ui::floating_menu(
            "picker-menu",
            ui::Placement::Below(key),
            if issue { 276. } else { 224. },
            move |panel| {
                panel
                    .children(
                        search.map(|field| {
                            div().flex_none().h(units(32.)).mb(units(GAP)).child(field)
                        }),
                    )
                    .child(ui::menu_list(&scroll, 166.).child(menu))
            },
            move |_, cx| {
                let _ = owner.update(cx, |this, cx| {
                    this.dismiss_menu(cx);
                    cx.notify();
                });
            },
        )
    }

    fn toggle(&mut self, id: String, cx: &mut Context<Self>) {
        if self.repos.held.iter().any(|r| r.id == id) {
            return;
        }
        self.menu = None;
        self.progress.0.remove(&id);
        self.error.clear();
        if self.picker.is_none() && self.query.is_empty() && !cx.reduce_motion() {
            let generation = self.movement.as_ref().map_or(1, |m| m.generation + 1);
            let before = self
                .repos
                .input
                .repos
                .iter()
                .map(|p| p.id.clone())
                .chain(self.repos.candidates("", false))
                .enumerate()
                .map(|(index, id)| (id, index))
                .collect();
            self.movement = Some(Movement {
                before,
                picked: self.repos.input.repos.len(),
                changed: id.clone(),
                generation,
            });
        }
        self.repos.toggle(id);
    }

    fn bases(&mut self, id: String, cx: &mut Context<Self>) {
        if matches!(&self.menu,Some(Menu::Bases(current,_)) if *current==id) {
            self.dismiss_menu(cx);
            return;
        }
        self.menu = Some(Menu::Bases(id.clone(), None));
        let target = id.clone();
        self.call(
            move |rpc| async move {
                RepositoryServiceClient::new(rpc.channel)
                    .branches(
                        rpc.identity
                            .request(v1::RepositoryServiceBranchesRequest { id }),
                    )
                    .await?
                    .into_inner()
                    .branches
                    .ok_or_else(|| Status::data_loss(strings::NO_BRANCHES))
            },
            move |this, result, _| {
                if !matches!(&this.menu,Some(Menu::Bases(id,None)) if *id==target) {
                    return;
                }
                match result {
                    Ok(branches) => {
                        this.error = branches.error;
                        this.open_menu(Menu::Bases(target, Some(branches.branches)));
                    }
                    Err(error) => {
                        this.error = error.message().into();
                        this.menu = None;
                    }
                }
            },
            cx,
        );
    }

    fn guiding(&self) -> bool {
        self.ask_for_summary || self.picker.as_ref().is_some_and(|p| !p.request.is_empty())
    }

    fn label(&self) -> &'static str {
        if self.guiding() {
            strings::SWITCH_GUIDED
        } else if self.picker.is_some() {
            strings::ADD_REPOSITORIES
        } else {
            strings::NEW_SESSION
        }
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let action = if self.uncertain {
            strings::CHECK_AGAIN
        } else if self.finished {
            strings::CLOSE
        } else if !self.ready {
            if self.seed.generation > 0 {
                strings::RECONNECT_DRAFT
            } else {
                strings::TRY_AGAIN
            }
        } else if self.ask_for_summary {
            strings::COPY_REQUEST
        } else if self.picker.is_some() {
            self.label()
        } else if self.agent_step {
            strings::CREATE
        } else {
            strings::CHOOSE_AGENT
        };
        let mut footer = row()
            .flex_none()
            .flex_wrap()
            .justify_end()
            .px(units(40.))
            .pt(units(14.))
            .pb(units(14.))
            .bg(rgb(RAIL));
        if self.picker.is_none() {
            for step in [false, true] {
                footer = footer.child(
                    div()
                        .w(units(18.))
                        .h(units(11.))
                        .border_b(units(4.))
                        .border_color(rgb(EDGE))
                        .bg(rgb(if !step || self.agent_step { BLUE } else { EDGE })),
                );
            }
        }
        let back = self.agent_step && !self.finished && !self.uncertain;
        let start = Control::button("assembly-next", action, Button::Primary).size(KeySize::Form);
        footer
            .child(div().flex_1())
            .child(bind(
                cx,
                Control::button(
                    "assembly-back",
                    if back { strings::BACK } else { strings::CANCEL },
                    Button::Neutral,
                )
                .size(KeySize::Form)
                .track(&self.safe),
                move |d, cx| {
                    if back {
                        d.agent_step = false;
                        d.error.clear();
                        d.focus = Some(d.name.read(cx).focus.clone());
                    } else {
                        d.close(cx);
                    }
                },
            ))
            .child(if self.fetching {
                start.disabled()
            } else {
                bind(cx, start, Self::next)
            })
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(handle) = window.focused(cx)
            && handle != self.frame
            && self.frame.contains(&handle, window)
        {
            self.resting = Some(handle);
        }
        let reveal = self.busy.is_none() && self.focus.is_some() && !self.stage.covered;
        if reveal && let Some(handle) = self.focus.take() {
            handle.focus(window, cx);
            self.reveal_field(window, cx);
        }
        self.menu_focus.clear();
        let shelf =
            self.busy.is_none() && !self.ask_for_summary && !self.finished && !self.uncertain;
        let narrow = self.stage.space.narrow();
        // Short waits keep the form's size, so it does not shrink and grow again.
        let roomy = !self.ask_for_summary
            && !self.finished
            && !self.uncertain
            && self.busy != Some(Busy::Working);
        let mut main = crate::ui::raised_panel()
            .w(units(544.))
            .max_w_full()
            .flex_1();
        if self.busy == Some(Busy::Working) {
            main = main.child(self.working(window, cx));
        } else if let Some(busy) = self.busy {
            main = main.child(div().p(units(40.)).child(match busy {
                Busy::Loading => strings::LOADING,
                Busy::Closing => "Closing…",
                _ => "Checking…",
            }));
        } else {
            let form = if self.uncertain {
                column()
                    .child(title(strings::CHECK_CREATION))
                    .child(self.slug().to_owned())
            } else if self.finished {
                column().child(title(strings::SESSION_SAVED))
            } else if self.picker.is_some() {
                self.picker(cx)
            } else if self.agent_step {
                self.agent(cx)
            } else {
                self.details(window, reveal, cx)
            };
            let mut body = column()
                .id("assembly-body")
                .track_scroll(&self.body_scroll)
                .flex_1()
                .overflow_y_scroll()
                .px(units(if narrow { 18. } else { 40. }))
                .py(units(32.))
                .child(form.flex_none());
            if narrow && shelf {
                body = body.child(
                    div()
                        .mt(units(14.))
                        .bg(rgb(CHROME))
                        .min_h(units(275.))
                        .flex_1()
                        .child(self.shelf(cx).h_full()),
                );
            }
            main = main.child(body);
            if !self.error.is_empty() {
                main = main.child(
                    div()
                        .id("assembly-error")
                        .role(gpui::Role::Status)
                        .aria_label(self.error.clone())
                        .max_h(units(80.))
                        .overflow_y_scroll()
                        .px(units(40.))
                        .py(units(8.))
                        .text_color(rgb(GOLD))
                        .child(self.error.clone()),
                );
            }
            main = main.child(self.footer(cx));
        }
        let panel = crate::ui::dialog(
            row(),
            "assembly",
            self.label(),
            ui::Edge::Outline,
            scale(window),
        )
        .gap_0()
        .items_stretch()
        .rounded(units(DIALOG_RADIUS))
        .h(units(match (roomy && narrow, self.busy) {
            (true, _) => self.stage.space.tallest(),
            (_, Some(Busy::Working)) => 360.,
            _ => 540.,
        }))
        .p(units(8.))
        .bg(rgb(CHROME))
        .child(main)
        .when(roomy && !narrow, |el| {
            let side = if shelf { self.shelf(cx) } else { column() };
            el.child(side.w(units(380.)).flex_none())
        });
        self.stage.cover(
            panel,
            if roomy { 940. } else { 560. },
            &self.frame.clone(),
            window,
            cx,
        )
    }
}
