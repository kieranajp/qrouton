pub(crate) mod agents;
pub(crate) mod brief;
use crate::{
    commands::{Copied, Intent},
    documents::{self, document_groups, repository_key},
    pane::{Controls, Draws, Event, LinkTargets, Sink, redraw, sink},
    session::{Mode, State, View},
    tabs::{document_title, loaded_heading},
    theme::*,
    ui::{
        self, Control, Status, Tone,
        pulls::{pull_label, pull_page, pull_row},
    },
};
use agents::{Model, Stage};
use gpui::{Context, Div, EventEmitter, Role, div, prelude::*, rgb};
use qrouton_rpc::v1::{
    AgentNode, AgentTree, PullRequestList, RepoStat, RepositoryDocuments, SessionDocument,
    SessionSummary, TodoDocument,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, SystemTime},
};

const PULL_HEIGHT: f32 = 28.;
/// How far a pull request’s hover reaches past its text.
const PULL_REACH: (f32, f32) = (8., 4.);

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
                .debug_selector(|| format!("tier-{label}"))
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

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Inputs {
    pub controls: Controls,
    pub width: f32,
    pub copied: Option<Copied>,
    /// Whether the window shows Overview, which is when its clock runs.
    pub on_screen: bool,
}

/// The part of the snapshot Overview draws besides what `Summary` works out from it.
#[derive(Default, PartialEq)]
struct Shown {
    connected: bool,
    mode: Mode,
    slug: String,
    name: String,
    summary: Option<SessionSummary>,
    /// When the brief was written.
    brief_at: String,
    tree: AgentTree,
    provider: String,
    repos: Vec<RepoStat>,
    pull_requests: Option<PullRequestList>,
    branch: String,
    todos: Vec<TodoDocument>,
    activity: String,
    documents: Vec<SessionDocument>,
    repository_documents: Vec<RepositoryDocuments>,
    links: Arc<LinkTargets>,
    /// The first heading of each loaded document whose listing has no title, by path.
    headings: HashMap<String, String>,
}

impl Shown {
    fn new(view: &View, provider: &str, links: &Arc<LinkTargets>) -> Self {
        let chrome = &view.chrome;
        let brief = chrome.session_brief.as_ref();
        Self {
            connected: matches!(view.status, State::Connected),
            mode: view.mode,
            slug: chrome.slug.clone(),
            name: chrome
                .sessions
                .iter()
                .find(|row| row.slug == chrome.slug)
                .map(|row| &row.name)
                .filter(|name| !name.is_empty())
                .unwrap_or(&chrome.slug)
                .clone(),
            summary: chrome.session_summary.clone(),
            brief_at: brief.map(|b| b.at.clone()).unwrap_or_default(),
            tree: view.tree.clone(),
            provider: provider.to_owned(),
            repos: chrome.repos.clone(),
            pull_requests: chrome.pull_requests.clone(),
            branch: chrome.branch.clone(),
            todos: chrome.todo_documents.clone(),
            activity: chrome.activity.clone(),
            documents: chrome.documents.clone(),
            repository_documents: chrome.repository_documents.clone(),
            links: links.clone(),
            headings: view
                .document_entries()
                .filter_map(|doc| Some((doc.path.clone(), loaded_heading(view, doc)?)))
                .collect(),
        }
    }
}

pub(crate) struct Panel {
    pub summary: Summary,
    inputs: Inputs,
    shown: Shown,
    draws: Draws,
    generation: usize,
    /// How often the clock redraws, and the task that does it.
    clock: Option<(Duration, gpui::Task<()>)>,
}

impl EventEmitter<Event> for Panel {}

impl Panel {
    pub fn new(draws: Draws, cx: &mut Context<Self>) -> Self {
        Self {
            summary: Summary::default(),
            inputs: Inputs {
                controls: Controls {
                    sink: sink(cx),
                    ..Default::default()
                },
                ..Default::default()
            },
            shown: Shown::default(),
            draws,
            generation: 0,
            clock: None,
        }
    }
    pub fn sink(&self) -> Sink {
        self.inputs.controls.sink.clone()
    }
    /// `drawing` says the window is mid-draw, when GPUI ignores a notify.
    pub fn accept(&mut self, next: Inputs, drawing: bool, cx: &mut Context<Self>) {
        if self.inputs == next {
            return;
        }
        let previous = std::mem::replace(&mut self.inputs, next);
        if !self.inputs.on_screen {
            // Coming back changes the inputs again, which redraws it and restarts the clock.
            self.clock = None;
            return;
        }
        let resized = Inputs {
            width: self.inputs.width,
            ..previous
        };
        redraw(drawing, self.inputs == resized, cx);
    }
    /// Changes something Overview draws.
    pub fn change(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut Summary)) {
        cx.notify();
        action(&mut self.summary)
    }

    pub fn reconcile(&mut self, old: &View, next: &View, reset: bool, cx: &mut Context<Self>) {
        let summary = &mut self.summary;
        if reset {
            summary.brief_closed = false;
            summary.brief.expanded = false;
            summary.scroll = Default::default();
            cx.notify();
        }
        if reset
            || old.tree != next.tree
            || old.chrome.stages_live != next.chrome.stages_live
            || old.chrome.session_summary != next.chrome.session_summary
        {
            summary.agents.update(next, reset);
            cx.notify();
        }
        if reset || old.chrome.session_brief != next.chrome.session_brief {
            summary.brief.update(next.chrome.session_brief.as_ref());
            cx.notify();
        }
    }
    /// Takes a new snapshot, after `reconcile` has compared it with the last one.
    pub fn sync(
        &mut self,
        view: &View,
        provider: &str,
        links: &Arc<LinkTargets>,
        cx: &mut Context<Self>,
    ) {
        let shown = Shown::new(view, provider, links);
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }

    fn bind(&self, control: Control, intent: Intent) -> ui::Action {
        self.inputs
            .controls
            .bind(control, intent, self.shown.connected)
            .reveal(&self.summary.scroll)
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = SystemTime::now();
        let nodes = &self.shown.tree.nodes;
        let counting = nodes.iter().any(|node| agents::counts_seconds(node, now));
        let every = Duration::from_secs(if counting { 1 } else { 60 });
        if self
            .clock
            .as_ref()
            .is_none_or(|(period, _)| *period != every)
        {
            let task = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(every).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            });
            self.clock = Some((every, task));
        }
        self.generation += 1;
        self.draws.count(|counts| counts.overview += 1);
        column().size_full().child(self.overview(cx))
    }
}

impl Panel {
    fn doc_link(&self, doc: &SessionDocument) -> ui::Action {
        let heading = self.shown.headings.get(&doc.path);
        let title = document_title(doc, heading.map(String::as_str));
        self.bind(documents::link(doc, title), Intent::Open(doc.path.clone()))
    }

    fn documents(&self) -> Div {
        let repositories = &self.shown.repository_documents;
        let grouped = |docs| documents::grouped(document_groups(docs), |_, doc| self.doc_link(doc));
        let mut docs = grouped(&self.shown.documents);
        for repo in repositories.iter().filter(|r| !r.documents.is_empty()) {
            let name = repository_key(repositories, repo).to_owned();
            docs = docs
                .child(small().px_2().py_1().child(name))
                .child(grouped(&repo.documents));
        }
        docs.when(
            documents::count(&self.shown.documents, repositories) == 0,
            |d| d.child(secondary().p_2().child("No documents yet")),
        )
    }

    fn overview(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let shown = &self.shown;
        let model = &self.summary;
        let compact = self.inputs.width < 470.;
        let mut body = column()
            .id("overview")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&model.scroll)
            .px(units(if compact { 20. } else { 40. }))
            .pt(units(26.))
            .pb(units(24.));
        let summary = shown.summary.as_ref().filter(|s| !s.text.is_empty());
        let titled = summary.is_none() && !shown.name.is_empty();
        let branch = Some(&shown.branch).filter(|b| !b.is_empty());
        let branch_line = |branch: &String| CODE.apply(mono(small())).child(branch.clone());
        if titled {
            body = body
                .child(
                    heading(READER_TITLE)
                        .id("session-title")
                        .debug_selector(|| "session-title".into())
                        .role(Role::Heading)
                        .aria_label(shown.name.clone())
                        .flex_none()
                        .child(shown.name.clone()),
                )
                .children(branch.map(|b| branch_line(b).flex_none().mt(units(GAP))))
                .child(div().h(units(18.)).flex_none());
        }
        let branch = branch.filter(|_| !titled);
        if let Some(summary) = summary {
            body = body.child(
                heading(SUMMARY)
                    .id("summary")
                    .debug_selector(|| "summary".into())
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
            let elapsed = age(&shown.brief_at);
            let header = row()
                .justify_between()
                .child(self.bind(
                    Control::disclosure("brief", "Session brief", "Brief", !model.brief_closed),
                    Intent::Brief,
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
                block = block.child(self.brief_content(cx));
            }
            body = body.child(block);
        }
        if shown.mode == Mode::Normal || !shown.repos.is_empty() {
            let mut repos = column().gap(units(6.));
            for repo in &shown.repos {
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
                if editable {
                    repos = repos.children(branch.map(branch_line));
                }
            }
            if shown.repos.is_empty() {
                repos = repos.child(secondary().child("No repositories yet"));
            }
            if shown.mode == Mode::Normal {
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
                                shown.slug.clone(),
                                crate::session_menu::Operation::Add,
                            ),
                        ),
                    ),
                );
            }
            body = body.child(
                tier(
                    if shown.repos.len() == 1 {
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
        if let Some(list) = &shown.pull_requests
            && !list.items.is_empty()
        {
            let room = self.inputs.width - if compact { 40. } else { 192. };
            let (x, y) = PULL_REACH;
            let mut pulls = column().mx(units(-x)).my(units(-y));
            for pr in &list.items {
                let id = format!("pr-{}-{}", pr.repo, pr.number);
                let content = div()
                    .size_full()
                    .px(units(x))
                    .child(pull_row(pr, room, None));
                let content = match pull_page(pr) {
                    Some(page) => {
                        let label = pull_label(pr).to_string();
                        let control = Control::dashboard(id, label, content, PULL_HEIGHT);
                        self.bind(control, page).into_any_element()
                    }
                    None => row()
                        .debug_selector(|| id.clone())
                        .id(id)
                        .h(units(PULL_HEIGHT))
                        .role(Role::Group)
                        .aria_label(pull_label(pr))
                        .child(content)
                        .into_any_element(),
                };
                pulls = pulls.child(content);
            }
            let heading = if list.items.len() == 1 {
                "Pull request"
            } else {
                "Pull requests"
            };
            body = body.child(tier(heading, column().child(pulls), compact).flex_none());
        }
        body = self.activity(body, compact);

        if let Some(branch) = branch
            && !shown.repos.iter().any(|r| r.role == "editing")
        {
            let line = column().child(branch_line(branch));
            body = body.child(tier("Branch", line, compact).flex_none());
        }
        for detail in [&shown.tree.coverage, &shown.tree.profile_label]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            body = body.child(secondary().mb_1().child(detail.clone()));
        }
        if !shown.todos.is_empty() {
            let mut todos = column();
            for todo in &shown.todos {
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
                ));
            }
            body = body.child(tier("To-dos", todos, compact).flex_none());
        }
        if !shown.activity.is_empty() {
            let nodes = &shown.tree.nodes;
            let status = if nodes.iter().any(|n| n.root && n.finished.is_none()) {
                Status::running(&shown.activity)
            } else {
                Status::agent(&shown.activity)
            };
            body =
                body.child(tier("Activity", column().child(status.inline()), compact).flex_none());
        }
        body.child(tier("Documents", self.documents(), compact).flex_none())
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

impl Panel {
    fn agent_info(&self, node: &AgentNode, root: bool, now: SystemTime) -> Div {
        let name: &str = if root {
            &self.shown.provider
        } else if !node.task_name.is_empty() {
            &node.task_name
        } else if !node.r#type.is_empty() {
            &node.r#type
        } else {
            &node.id
        };
        let status = Status::running(&node.state);
        let timing = agents::duration(node, now);
        let activity = &self.summary.agents;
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
                &agents::tokens(node.tokens),
            ]
            .into_iter()
            .filter(|s| !s.is_empty() && *s != name)
            {
                info = info.child(secondary().child(detail.clone()));
            }
            info = info.child(secondary().child(status.0));
            for doc in &node.documents {
                info = info.child(self.doc_link(doc));
            }
            row = row.child(info.id(format!("details-{}-{}", node.run, node.id)));
        }
        row
    }
    fn activity(&self, mut body: gpui::Stateful<Div>, compact: bool) -> gpui::Stateful<Div> {
        let now = SystemTime::now();
        let tree = &self.shown.tree;
        let activity = &self.summary.agents;
        for (index, run) in activity.model.runs.iter().enumerate() {
            if index > 0 {
                body = body.child(secondary().mt_2().child("Previous run"));
            }
            if let Some(i) = run.root {
                body = body.child(
                    tier(
                        &self.shown.provider,
                        self.agent_info(&tree.nodes[i], true, now),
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
                    rows = rows.child(self.agent_info(&tree.nodes[i], false, now));
                }
                if count > visible {
                    let more = Control::button(
                        format!("more-{}-{name}", run.id),
                        format!("Show {} more", count - visible),
                        crate::ui::Button::Neutral,
                    )
                    .size(crate::ui::KeySize::Small);
                    rows = rows.child(row().mt(units(6.)).child(
                        self.bind(more, Intent::Agent(activity.revision, Toggle::More(key))),
                    ));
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
                    column().child(secondary().child("No agent activity reported")),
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
                        d.child(secondary().ml(units(4.)).child(status))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Popup,
        session::{Rpc, channels},
        window::{DrawCounts, Workbench},
    };
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use qrouton_rpc::v1::{GitHubPullRequest, SessionBrief, SessionRow, Stages, Tab};
    use std::path::PathBuf;

    fn open(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
        let (commands, _, _) = channels(PathBuf::new().into(), Mode::Normal);
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.sessions.push(SessionRow {
            slug: "first".into(),
            ..Default::default()
        });
        for kind in ["overview", "other"] {
            view.surfaces.tabs.push(Tab {
                id: kind.into(),
                kind: kind.into(),
                ..Default::default()
            });
        }
        let (_, updates) = tokio::sync::watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.run_until_parked();
        (root, cx)
    }
    fn change(
        root: &Entity<Workbench>,
        cx: &mut VisualTestContext,
        change: impl FnOnce(&mut View),
    ) {
        root.update(cx, |w, cx| {
            let mut next = w.view.clone();
            change(&mut next);
            w.receive(Arc::new(next), cx);
        });
        cx.run_until_parked();
    }
    fn draws(root: &Entity<Workbench>, cx: &mut VisualTestContext) -> DrawCounts {
        root.read_with(cx, |w, _| w.draw_counts())
    }

    #[gpui::test]
    fn the_clock_stops_off_screen_and_restarts_with_overview(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (root, cx) = open(cx);
        change(&root, cx, |v| v.rpc = Some(Rpc::unreachable(&runtime)));
        let running = |cx: &mut VisualTestContext| {
            let start = draws(&root, cx).overview;
            cx.executor().advance_clock(Duration::from_secs(60));
            cx.run_until_parked();
            let clock = root.read_with(cx, |w, cx| w.overview.read(cx).clock.is_some());
            (clock, draws(&root, cx).overview - start)
        };
        assert_eq!(running(cx), (true, 1));
        change(&root, cx, |v| v.surfaces.selected = "other".into());
        assert_eq!(running(cx), (false, 0));
        change(&root, cx, |v| v.surfaces.selected = "overview".into());
        assert_eq!(running(cx), (true, 1));
        root.update(cx, |w, cx| w.new_session(String::new(), cx));
        cx.run_until_parked();
        assert!(root.read_with(cx, |w, _| w.form_open()));
        assert_eq!(running(cx), (true, 1));
        // A restarted daemon closes the form.
        change(&root, cx, |v| {
            v.rpc.as_mut().unwrap().identity.instance = "restarted".into()
        });
        assert!(!root.read_with(cx, |w, _| w.form_open()));
        assert_eq!(running(cx), (true, 1));
    }

    // Agent times show seconds, so a minute's clock would leave them standing still.
    #[gpui::test]
    fn a_working_agent_redraws_overview_each_second_until_it_finishes(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let seconds = |cx: &mut VisualTestContext| {
            let start = draws(&root, cx).overview;
            for _ in 0..5 {
                cx.executor().advance_clock(Duration::from_secs(1));
                cx.run_until_parked();
            }
            draws(&root, cx).overview - start
        };
        assert_eq!(seconds(cx), 0);
        change(&root, cx, |v| {
            v.tree.nodes.push(AgentNode {
                state: "working".into(),
                ..Default::default()
            })
        });
        assert_eq!(seconds(cx), 0);
        change(&root, cx, |v| {
            let started = SystemTime::now() - Duration::from_secs(65);
            v.tree.nodes[0].started = Some(started.into());
        });
        assert_eq!(seconds(cx), 5);
        change(&root, cx, |v| v.tree.nodes[0].state = "done".into());
        assert_eq!(seconds(cx), 0);
    }

    #[gpui::test]
    fn each_value_the_window_pushes_redraws_overview(cx: &mut TestAppContext) {
        type Change = fn(&mut Workbench, &mut Context<Workbench>);
        let changes: [(&str, Change); 4] = [
            ("nothing", |_, _| ()),
            ("menu", |w, _| w.popup = Some(Popup::App)),
            ("no menu", |w, _| w.popup = None),
            ("copied", |w, cx| {
                w.copy_with_feedback("".into(), Copied::Link("a".into()), cx)
            }),
        ];
        let (root, cx) = open(cx);
        for (name, change) in changes {
            let start = draws(&root, cx);
            root.update(cx, |w, cx| {
                change(w, cx);
                cx.notify();
            });
            cx.run_until_parked();
            let end = draws(&root, cx);
            assert!(end.root > start.root, "{name}");
            assert_eq!(end.overview > start.overview, name != "nothing", "{name}");
        }
    }

    #[gpui::test]
    fn each_part_of_a_snapshot_overview_shows_redraws_it(cx: &mut TestAppContext) {
        let changes: [(&str, fn(&mut View)); 18] = [
            ("nothing", |v| v.chrome.sessions[0].docs = 3),
            ("name", |v| v.chrome.sessions[0].name = "renamed".into()),
            ("mode", |v| v.mode = Mode::Fixture),
            ("summary", |v| {
                v.chrome.session_summary.get_or_insert_default().text = "Done".into()
            }),
            ("brief", |v| {
                v.chrome.session_brief = Some(SessionBrief {
                    text: "Brief".into(),
                    ..Default::default()
                })
            }),
            ("brief time", |v| {
                v.chrome.session_brief.as_mut().unwrap().at = "2026-12-28T00:00:00Z".into()
            }),
            ("agents", |v| v.tree.nodes.push(AgentNode::default())),
            ("live stage", |v| {
                v.chrome.stages_live = Some(Stages {
                    plan: true,
                    ..Default::default()
                })
            }),
            ("provider", |v| v.chrome.sessions[0].runner = "codex".into()),
            ("repositories", |v| v.chrome.repos.push(RepoStat::default())),
            ("pull requests", |v| {
                let list = v.chrome.pull_requests.get_or_insert_default();
                list.items.push(GitHubPullRequest::default())
            }),
            ("branch", |v| v.chrome.branch = "other".into()),
            ("to-dos", |v| {
                v.chrome.todo_documents.push(TodoDocument::default())
            }),
            ("to-do count", |v| v.chrome.todo_documents[0].open = 1),
            ("activity", |v| v.chrome.activity = "working".into()),
            ("documents", |v| {
                v.chrome.documents.push(SessionDocument::default())
            }),
            ("document title", |v| {
                v.chrome.documents[0].title = "Plan".into()
            }),
            ("repository documents", |v| {
                v.chrome
                    .repository_documents
                    .push(RepositoryDocuments::default())
            }),
        ];
        let (root, cx) = open(cx);
        for (name, edit) in changes {
            let start = draws(&root, cx);
            change(&root, cx, edit);
            let end = draws(&root, cx);
            assert!(end.root > start.root, "{name}");
            let unseen = name == "nothing";
            assert_eq!(end.overview > start.overview, !unseen, "{name}");
        }
    }
}
