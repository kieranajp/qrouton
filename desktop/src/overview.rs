pub(crate) mod agents;
use crate::session::{State, View};
use agents::{Model, Stage};
use std::{cell::RefCell, rc::Rc, time::SystemTime};
pub(crate) mod brief;
use crate::{
    commands::{Intent, Layer, Popup, SubmenuKind},
    theme::*,
    ui::{Control, MenuItem, Status, Tone},
    window::Workbench,
};
use gpui::{Context, Div, Role, div, prelude::*, rgb};
use qrouton_rpc::v1::{AgentNode, RepoStat, SessionDocument};
use std::collections::{HashMap, HashSet};

pub fn changes(repo: &RepoStat) -> String {
    match repo.role.as_str() {
        "reference" => "Read-only reference".into(),
        "editing" if repo.measured => format!(
            "Editable, {} commit{}",
            repo.commits,
            if repo.commits == 1 { "" } else { "s" }
        ),
        "editing" => "Editable, changes unknown".into(),
        _ => "Role unknown".into(),
    }
}

pub fn hierarchy(nodes: &[AgentNode]) -> Vec<(usize, &AgentNode)> {
    let mut groups = HashMap::<&str, Vec<&AgentNode>>::new();
    for node in nodes {
        groups.entry(&node.run).or_default().push(node);
    }
    let mut runs = groups.into_values().collect::<Vec<_>>();
    runs.sort_by_key(|group| {
        let root = group.iter().find(|n| n.root);
        let done = root.is_none_or(|n| matches!(n.state.as_str(), "done" | "ended" | "failed"));
        let start = root.and_then(|n| n.started.as_ref()).map(|s| s.seconds);
        (done, std::cmp::Reverse(start), group[0].run.as_str())
    });
    let mut rows = Vec::new();
    for group in runs {
        let mut children = HashMap::<&str, Vec<&AgentNode>>::new();
        for n in &group {
            if !n.root && !n.parent.is_empty() {
                children.entry(&n.parent).or_default().push(n);
            }
        }
        let mut seen = HashSet::new();
        for node in group
            .iter()
            .filter(|n| n.root)
            .chain(group.iter().filter(|n| !n.root))
        {
            let mut stack = vec![(0, *node)];
            while let Some((depth, n)) = stack.pop() {
                if seen.insert(&n.id) {
                    rows.push((depth, n));
                    if let Some(subs) = children.get(n.id.as_str()) {
                        stack.extend(subs.iter().rev().map(|s| (depth + 1, *s)));
                    }
                }
            }
        }
    }
    rows
}
fn tier(label: &str, content: Div, compact: bool) -> Div {
    div()
        .flex()
        .gap(units(if compact { 6. } else { 0. }))
        .when(compact, |d| d.flex_col())
        .py(units(16.))
        .border_t_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .when(!compact, |d| d.w(units(112.)))
                .flex_none()
                .text_color(rgb(DIM))
                .child(label.to_owned()),
        )
        .child(content.when(!compact, |d| d.flex_1()).min_w_0())
}

#[derive(Default)]
pub(crate) struct Summary {
    pub agents: Activity,
    pub brief: brief::Brief,
    pub brief_closed: bool,
    pub scroll: gpui::ScrollHandle,
}

pub(crate) struct Overview {
    pub view: gpui::Entity<Panel>,
    model: Rc<RefCell<Summary>>,
}

pub(crate) struct Panel {
    owner: gpui::WeakEntity<Workbench>,
    model: Rc<RefCell<Summary>>,
    generation: usize,
    clock: Option<gpui::Task<()>>,
}

impl Overview {
    pub fn new(cx: &mut Context<Workbench>) -> Self {
        let main = cx.entity();
        let model = Rc::new(RefCell::new(Summary::default()));
        let view = cx.new(|cx: &mut Context<Panel>| {
            cx.observe(&main, |panel, main, cx| {
                let main = main.read(cx);
                let view = &main.view;
                if !main.showing_form()
                    && matches!(view.status, State::Connected)
                    && !view.chrome.slug.is_empty()
                    && view.selected_kind() == "overview"
                {
                    cx.notify();
                } else {
                    panel.clock = None;
                }
            })
            .detach();
            Panel {
                owner: main.downgrade(),
                model: model.clone(),
                generation: 0,
                clock: None,
            }
        });
        Self { view, model }
    }

    pub fn read(&self) -> std::cell::Ref<'_, Summary> {
        self.model.borrow()
    }

    pub fn update(&self, action: impl FnOnce(&mut Summary)) {
        action(&mut self.model.borrow_mut())
    }

    pub fn reconcile(&self, old: &View, next: &View, reset: bool) {
        let mut model = self.model.borrow_mut();
        if reset {
            model.brief_closed = false;
            model.brief.expanded = false;
            model.scroll = Default::default();
        }
        if reset
            || old.tree != next.tree
            || old.chrome.stages_live != next.chrome.stages_live
            || old.chrome.session_summary != next.chrome.session_summary
        {
            model.agents.update(next, reset);
        }
        if reset || old.chrome.session_brief != next.chrome.session_brief {
            model.brief.update(next.chrome.session_brief.as_ref());
        }
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.clock.get_or_insert_with(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(60))
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
        });
        self.generation += 1;
        self.owner
            .update(cx, |main, cx| {
                column().size_full().child(main.overview(
                    main.work_width() < 470.,
                    self.generation,
                    cx,
                ))
            })
            .unwrap_or_else(|_| column())
    }
}

pub(crate) const DOC_MENU_WIDTH: f32 = 294.;

fn document_age(at: Option<prost_types::Timestamp>, now: SystemTime) -> Option<String> {
    let at = at?;
    if !(1..=253402300799).contains(&at.seconds) || !(0..1_000_000_000).contains(&at.nanos) {
        return None;
    }
    let elapsed = now
        .duration_since(SystemTime::try_from(at).ok()?)
        .unwrap_or_default()
        .as_secs();
    Some(match elapsed {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", elapsed / 60),
        3600..86400 => format!("{}h ago", elapsed / 3600),
        _ => format!("{}d ago", elapsed / 86400),
    })
}

fn document_groups(docs: &[SessionDocument]) -> Vec<(String, Vec<&SessionDocument>)> {
    let mut groups = ["Research", "Spec", "Plan"]
        .map(|kind| (kind.to_owned(), Vec::new()))
        .to_vec();
    for doc in docs {
        let kind = if doc.kind.is_empty() {
            "Other"
        } else {
            &doc.kind
        };
        if let Some((_, rows)) = groups
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(kind))
        {
            rows.push(doc);
        } else {
            groups.push((sentence(kind), vec![doc]));
        }
    }
    groups.retain(|(_, rows)| !rows.is_empty());
    for (_, rows) in &mut groups {
        rows.sort_by_key(|doc| {
            std::cmp::Reverse(
                doc.id
                    .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                    .parse::<u64>()
                    .ok(),
            )
        });
    }
    groups
}

fn document_control(doc: &SessionDocument, title: String) -> Control {
    Control::link(
        format!("document-{}", doc.path),
        doc.name.clone(),
        title,
        (!doc.id.is_empty()).then_some(doc.id.as_str()),
        None,
    )
}

impl Workbench {
    fn doc_link(&self, doc: &SessionDocument, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = doc
            .name
            .strip_prefix(&doc.id)
            .unwrap_or(&doc.name)
            .trim_start_matches('-')
            .trim_end_matches(".md")
            .replace('-', " ");
        self.bind(
            document_control(doc, title),
            Intent::Open(doc.path.clone()),
            cx,
        )
    }

    fn session_documents(&self, layer: Layer, cx: &Context<Self>) -> Div {
        let now = SystemTime::now();
        let mut docs = column();
        for (kind, rows) in document_groups(&self.view.chrome.documents) {
            docs = docs.child(
                small()
                    .px_2()
                    .py_1()
                    .flex_none()
                    .id(format!("group-{kind}"))
                    .role(Role::Heading)
                    .aria_label(kind.clone())
                    .child(kind),
            );
            for doc in rows {
                let item = Control::session_document(
                    format!("document-{}", doc.path),
                    doc.name.clone(),
                    crate::tabs::document_caption(&doc.name, &doc.id),
                    &doc.id,
                    document_age(doc.at, now),
                );
                docs = docs.child(self.bind_in(layer, item, Intent::Open(doc.path.clone()), cx));
            }
        }
        docs
    }

    fn documents(&self, cx: &mut Context<Self>) -> Div {
        let chrome = &self.view.chrome;
        let mut docs = self.session_documents(Layer::Workbench, cx);
        for repo in &chrome.repository_documents {
            docs = docs.child(small().px_2().py_1().child(repo.name.clone()));
            for doc in &repo.documents {
                docs = docs.child(self.doc_link(doc, cx));
            }
        }
        if chrome.documents.is_empty() && chrome.repository_documents.is_empty() {
            docs = docs.child(small().p_2().child("No documents yet"));
        }
        docs
    }

    pub(crate) fn documents_left(&self) -> f32 {
        (self.rail_width() + self.agent_width() - DOC_MENU_WIDTH - 12.).max(8.)
    }

    pub(crate) fn repository(&self, name: &str) -> Option<&qrouton_rpc::v1::RepositoryDocuments> {
        self.view
            .chrome
            .repository_documents
            .iter()
            .find(|r| r.name == name && !r.documents.is_empty())
    }

    pub(crate) fn document_menu(&self, cx: &mut Context<Self>) -> Div {
        let chrome = &self.view.chrome;
        let mut docs = self.session_documents(Layer::Menu, cx);
        let mut repos = chrome
            .repository_documents
            .iter()
            .filter(|r| !r.documents.is_empty())
            .peekable();
        if repos.peek().is_some() {
            docs = docs.child(
                menu_caption()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .child("In-repo"),
            );
        } else if chrome.documents.is_empty() {
            docs = docs.child(menu_caption().p_2().child("No documents yet"));
        }
        for repo in repos {
            let kind = SubmenuKind::Repository(repo.name.clone());
            let child = self
                .popup
                .as_ref()
                .and_then(Popup::child)
                .filter(|child| child.kind == kind);
            let mut item = Control::menu(kind.id(), repo.name.clone(), MenuItem::Submenu)
                .latched(child.is_some());
            if let Some(child) = child {
                let mut body = column();
                for doc in &repo.documents {
                    body = body.child(self.bind_in(
                        Layer::Menu,
                        document_control(doc, doc.name.clone()),
                        Intent::RepositoryDocument(repo.name.clone(), doc.path.clone()),
                        cx,
                    ));
                }
                let flip = self.documents_left() + DOC_MENU_WIDTH * 2. - 14. > self.width;
                item = item.content(|el| {
                    el.bg(rgb(EDGE))
                        .child(self.submenu(child, DOC_MENU_WIDTH, flip, body))
                });
            }
            docs = docs.child(self.bind_in(Layer::Menu, item, Intent::Submenu(kind), cx));
        }
        self.brief_links(docs, cx)
    }
    fn overview(
        &self,
        compact: bool,
        generation: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.count_draw(|counts| counts.overview += 1);
        let chrome = &self.view.chrome;
        let tree = &self.view.tree;
        let model = self.overview.read();
        let mut body = column()
            .id("overview")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&model.scroll)
            .px(units(if compact { 20. } else { 40. }))
            .pt(units(26.))
            .pb(units(24.));
        if let Some(summary) = chrome
            .session_summary
            .as_ref()
            .filter(|s| !s.text.is_empty())
        {
            body = body.child(
                heading(SUMMARY)
                    .id("summary")
                    .role(Role::Heading)
                    .aria_label(summary.text.clone())
                    .flex_none()
                    .child(summary.text.clone()),
            );
            let mut context = String::new();
            if !summary.stage.is_empty() {
                let stage = Stage::parse(&summary.stage)
                    .map(|s| s.label().to_owned())
                    .unwrap_or_else(|| sentence(&summary.stage));
                context = format!("As of {stage}");
            }
            let elapsed = age(&summary.at);
            if !elapsed.is_empty() {
                if !context.is_empty() {
                    context.push_str(", ");
                }
                context.push_str(&elapsed);
            }
            if !context.is_empty() {
                body = body.child(div().text_color(rgb(QUIET)).mt(units(GAP)).child(context));
            }
            body = body.child(div().h(units(18.)).flex_none());
        }
        if !model.brief.is_empty() {
            let elapsed = chrome
                .session_brief
                .as_ref()
                .map(|b| age(&b.at))
                .unwrap_or_default();
            let header = row()
                .justify_between()
                .child(self.bind(
                    Control::disclosure("brief", "Session brief", "Brief", !model.brief_closed),
                    Intent::Brief,
                    cx,
                ))
                .child(div().text_color(rgb(QUIET)).child(elapsed));
            let mut block = column()
                .flex_none()
                .pt(units(18.))
                .pb(units(14.))
                .border_t_1()
                .border_color(rgb(LINE))
                .child(header);
            if !model.brief_closed {
                block = block.child(self.brief_content(generation, cx));
            }
            body = body.child(block);
        }
        if let Some(list) = &chrome.pull_requests {
            for pr in &list.items {
                let title = format!("{} #{} · {}", sentence(&pr.state), pr.number, pr.title);
                let content = row()
                    .id(format!("pr-{}-{}", pr.repo, pr.number))
                    .role(Role::Group)
                    .aria_label(title)
                    .child(icon(Icon::Tree, DIM))
                    .child(div().min_w_0().flex_1().child(pr.title.clone()))
                    .child(div().text_color(rgb(DIM)).child(sentence(&pr.state)))
                    .child(CODE.apply(mono(small())).child(format!("#{}", pr.number)));
                body =
                    body.child(tier("Pull request", column().child(content), compact).flex_none());
            }
        }
        body = self.activity(body, compact, cx);
        if self.view.mode == crate::session::Mode::Normal || !chrome.repos.is_empty() {
            let mut repos = column().gap(units(6.));
            for repo in &chrome.repos {
                let editable = repo.role == "editing";
                let mut line = row()
                    .flex_wrap()
                    .child(icon(if editable { Icon::Edit } else { Icon::Lock }, QUIET))
                    .child(
                        LABEL
                            .apply(mono(div()))
                            .flex_1()
                            .min_w(units(95.))
                            .child(repo.name.clone()),
                    )
                    .child(small().text_color(rgb(QUIET)).child(changes(repo)));
                if editable && repo.measured {
                    line = line
                        .child(
                            small()
                                .text_color(rgb(GREEN))
                                .child(format!("+{}", repo.insertions)),
                        )
                        .child(
                            small()
                                .text_color(rgb(RED))
                                .child(format!("−{}", repo.deletions)),
                        );
                }
                repos = repos.child(line);
                if editable && !chrome.branch.is_empty() {
                    repos = repos.child(CODE.apply(mono(small())).child(chrome.branch.clone()));
                }
            }
            if chrome.repos.is_empty() {
                repos = repos.child(small().child("No repositories yet"));
            }
            if self.view.mode == crate::session::Mode::Normal {
                repos = repos.child(
                    row().child(
                        self.bind(
                            Control::icon(
                                "add-repos",
                                "Add repos",
                                crate::ui::ActionIcon::Add,
                                Some("Add repos"),
                            )
                            .size(crate::ui::KeySize::Small),
                            Intent::Session(
                                chrome.slug.clone(),
                                crate::session_menu::Operation::Add,
                            ),
                            cx,
                        ),
                    ),
                );
            }
            body = body.child(
                tier(
                    if chrome.repos.len() == 1 {
                        "Repository"
                    } else {
                        "Repositories"
                    },
                    repos,
                    compact,
                )
                .flex_none(),
            );
        }

        if !chrome.branch.is_empty() && !chrome.repos.iter().any(|r| r.role == "editing") {
            body = body.child(
                tier(
                    "Branch",
                    column().child(CODE.apply(mono(small())).child(chrome.branch.clone())),
                    compact,
                )
                .flex_none(),
            );
        }
        for detail in [&tree.coverage, &tree.profile_label]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            body = body.child(small().mb_1().child(detail.clone()));
        }
        if !chrome.todo_documents.is_empty() {
            let mut todos = column();
            for todo in &chrome.todo_documents {
                let path = todo.path.clone();
                todos = todos.child(self.bind(
                    Control::link(
                        format!("todo-{path}"),
                        todo.title.clone(),
                        todo.title.clone(),
                        None,
                        Some(todo.open),
                    ),
                    Intent::Open(path),
                    cx,
                ));
            }
            body = body.child(tier("Todos", todos, compact).flex_none());
        }
        if !chrome.activity.is_empty() {
            body = body.child(
                tier(
                    "Activity",
                    column().child(Status::agent(&chrome.activity).inline()),
                    compact,
                )
                .flex_none(),
            );
        }
        body.child(tier("Documents", self.documents(cx), compact).flex_none())
    }
}

type GroupKey = (String, Stage);
#[derive(Default)]
pub(crate) struct Activity {
    pub revision: usize,
    model: Model,
    open: HashMap<GroupKey, bool>,
    more: HashSet<GroupKey>,
    details: HashSet<(String, String)>,
}
#[derive(Clone, PartialEq)]
pub(crate) enum Toggle {
    Stage(GroupKey, bool),
    More(GroupKey),
    Detail(String, String),
}

impl Activity {
    pub fn update(&mut self, view: &crate::session::View, reset: bool) {
        self.revision += 1;
        self.model = Model::new(view);
        let valid = |(run, stage): &GroupKey| {
            !reset
                && self
                    .model
                    .runs
                    .iter()
                    .any(|r| r.id == *run && r.groups.iter().any(|g| g.stage == *stage))
        };
        self.open.retain(|k, _| valid(k));
        self.more.retain(valid);
        self.details.retain(|(run, id)| {
            !reset && view.tree.nodes.iter().any(|n| n.run == *run && n.id == *id)
        });
    }
    pub fn toggle(&mut self, toggle: Toggle) {
        match toggle {
            Toggle::Stage(key, open) => {
                self.open.insert(key, open);
            }
            Toggle::More(key) => {
                self.more.insert(key);
            }
            Toggle::Detail(run, id) => {
                let key = (run, id);
                if !self.details.remove(&key) {
                    self.details.insert(key);
                }
            }
        }
    }
}

fn age(at: &str) -> String {
    let Some(elapsed) = at
        .parse::<prost_types::Timestamp>()
        .ok()
        .and_then(|t| SystemTime::try_from(t).ok())
        .and_then(|t| crate::ui::age(t, SystemTime::now()))
    else {
        return String::new();
    };
    if elapsed.as_ref() == crate::strings::NOW {
        elapsed.to_string()
    } else {
        format!("{elapsed} ago")
    }
}

impl Workbench {
    fn agent_info(
        &self,
        node: &AgentNode,
        root: bool,
        now: SystemTime,
        cx: &mut Context<Self>,
    ) -> Div {
        let name: &str = if root {
            self.provider()
        } else if !node.task_name.is_empty() {
            &node.task_name
        } else if !node.r#type.is_empty() {
            &node.r#type
        } else {
            &node.id
        };
        let status = Status::agent(&node.state);
        let timing = agents::duration(node, now);
        let activity = &self.overview.read().agents;
        let expanded = activity
            .details
            .contains(&(node.run.clone(), node.id.clone()));
        let mut row = column();
        let label = if root {
            status.0.clone()
        } else {
            name.replace('_', " ")
        };
        let state = if root || matches!(status.1, Tone::Success) {
            String::new()
        } else {
            status.0.clone()
        };
        let title = format!("{name} · {} {timing}", status.0);
        let control = agent_row(
            format!("agent-{}-{}", node.run, node.id),
            title,
            expanded,
            label,
            state,
            timing,
            root.then_some(match status.1 {
                Tone::Working => WORKING,
                Tone::Success => GREEN,
                Tone::Failure => RED,
                _ => DIM,
            }),
        );
        row = row.child(self.bind(
            control,
            Intent::Agent(
                activity.revision,
                Toggle::Detail(node.run.clone(), node.id.clone()),
            ),
            cx,
        ));
        if expanded {
            let mut info = column().gap(units(3.)).p_2().bg(rgb(SHELL));
            for detail in [
                &node.task_name,
                &node.r#type,
                &node.description,
                &node.reason,
                &node.tool,
                &node.target,
                &node.last_message,
            ]
            .into_iter()
            .filter(|s| !s.is_empty() && *s != name)
            {
                info = info.child(small().child(detail.clone()));
            }
            info = info.child(small().child(status.0));
            for doc in &node.documents {
                info = info.child(self.doc_link(doc, cx));
            }
            row = row.child(info.id(format!("details-{}-{}", node.run, node.id)));
        }
        row
    }
    fn activity(
        &self,
        mut body: gpui::Stateful<Div>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let now = SystemTime::now();
        let tree = &self.view.tree;
        let model = self.overview.read();
        let activity = &model.agents;
        for (index, run) in activity.model.runs.iter().enumerate() {
            if index > 0 {
                body = body.child(small().mt_2().child("Previous run"));
            }
            if let Some(i) = run.root {
                body = body.child(
                    tier(
                        self.provider(),
                        self.agent_info(&tree.nodes[i], true, now, cx),
                        compact,
                    )
                    .flex_none(),
                );
            }
            if run.groups.is_empty() {
                continue;
            }
            let mut groups = column().when(!compact, |d| d.mt(units(-8.))).mb(units(10.));
            for group in &run.groups {
                let key = (run.id.clone(), group.stage);
                let open = activity
                    .open
                    .get(&key)
                    .copied()
                    .unwrap_or(index == 0 && group.current);
                let name = group.stage.label();
                let count = group.rows.len();
                let duration = group.duration(&tree.nodes, now);
                let title = format!(
                    "{name} · {count} agent{} {duration}",
                    if count == 1 { "" } else { "s" }
                );
                groups = groups.child(self.bind(
                    agent_row(
                        format!("group-{}-{name}", run.id),
                        title,
                        open,
                        name.into(),
                        count.to_string(),
                        duration,
                        Some(group.stage.color()),
                    ),
                    Intent::Agent(activity.revision, Toggle::Stage(key.clone(), !open)),
                    cx,
                ));
                if !open {
                    continue;
                }
                let visible = if activity.more.contains(&key) {
                    count
                } else {
                    count.min(5)
                };
                let mut rows = column().pl(units(17.)).pr(units(20.));
                for &i in &group.rows[..visible] {
                    rows = rows.child(self.agent_info(&tree.nodes[i], false, now, cx));
                }
                if count > visible {
                    let more = Control::button(
                        format!("more-{}-{name}", run.id),
                        format!("Show {} more", count - visible),
                        crate::ui::Button::Neutral,
                    )
                    .size(crate::ui::KeySize::Small);
                    rows = rows.child(row().mt(units(6.)).child(self.bind(
                        more,
                        Intent::Agent(activity.revision, Toggle::More(key)),
                        cx,
                    )));
                }
                groups = groups.child(rows);
            }
            body = body.child(
                tier(
                    &format!("Agents\n{} finished", run.finished),
                    groups,
                    compact,
                )
                .flex_none(),
            );
        }
        if tree.nodes.is_empty() {
            body = body.child(
                tier(
                    "Agents",
                    column().child(small().child("No agent activity reported")),
                    compact,
                )
                .flex_none(),
            );
        }
        body
    }
}

pub fn agent_row(
    id: String,
    name: String,
    open: bool,
    label: String,
    status: String,
    time: String,
    stage: Option<u32>,
) -> Control {
    let group = stage.is_some() && !status.is_empty();
    Control::feature(id, name).content(|d| {
        d.aria_expanded(open)
            .px_0()
            .h_auto()
            .w_full()
            .min_h(units(if group {
                36.
            } else if stage.is_some() {
                20.
            } else {
                26.
            }))
            .when_some(stage, |d, color| {
                d.child(div().flex_none().size(units(8.)).bg(rgb(color)))
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .text_color(rgb(if stage.is_some() { BRIGHT } else { ON_KEY }))
                    .child(div().truncate().child(label))
                    .when(!status.is_empty(), |d| {
                        d.child(small().ml(units(4.)).child(status))
                    }),
            )
            .when(!time.is_empty(), |d| {
                d.child(CODE.apply(mono(small())).child(time))
            })
            .when(group || open, |d| {
                d.child(icon(if open { Icon::Down } else { Icon::Right }, QUIET))
            })
    })
}

#[test]
fn compact_document_ages_keep_whole_days_and_omit_invalid_dates() {
    use std::time::{Duration, UNIX_EPOCH};
    let now = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    for (seconds, expected) in [
        (-1, "just now"),
        (59, "just now"),
        (60, "1m ago"),
        (3599, "59m ago"),
        (3600, "1h ago"),
        (86399, "23h ago"),
        (86400, "1d ago"),
        (8640000, "100d ago"),
    ] {
        let at = prost_types::Timestamp {
            seconds: 2_000_000_000 - seconds,
            nanos: 0,
        };
        assert_eq!(document_age(Some(at), now).as_deref(), Some(expected));
    }
    assert!(document_age(None, now).is_none());
    for (seconds, nanos) in [(0, 0), (1, -1), (1, 1_000_000_000), (253402300800, 0)] {
        assert!(document_age(Some(prost_types::Timestamp { seconds, nanos }), now).is_none());
    }
}

#[test]
fn review_order_is_numeric_even_when_older_and_stable_for_ties_and_missing_ids() {
    let docs = [
        ("PLAN", "P1"),
        ("audit", "A5"),
        ("plan", ""),
        ("spec", "S7"),
        ("PLAN", "P9"),
        ("PLAN", "P10"),
        ("RESEARCH", "R2"),
        ("PLAN", "P99"),
        ("plan", "P9"),
        ("todo", "T3"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (kind, id))| SessionDocument {
        kind: kind.into(),
        id: id.into(),
        path: i.to_string(),
        at: Some(prost_types::Timestamp {
            seconds: 100 - i as i64,
            nanos: 0,
        }),
        ..Default::default()
    })
    .collect::<Vec<_>>();
    let groups = document_groups(&docs);
    assert_eq!(
        groups
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["Research", "Spec", "Plan", "Audit", "Todo"]
    );
    assert_eq!(
        groups[2]
            .1
            .iter()
            .map(|doc| doc.path.as_str())
            .collect::<Vec<_>>(),
        ["7", "5", "4", "8", "0", "2"]
    );
}
