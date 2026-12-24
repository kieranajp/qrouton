use crate::{session::Action, theme::*, window::Workbench};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, rgb};
use qrouton_rpc::v1::{AgentNode, RepoStat, SessionBrief, SessionDocument};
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

pub fn brief_lines(brief: &SessionBrief) -> impl Iterator<Item = (bool, &str)> {
    brief.text.lines().map(|line| {
        if !brief.plain_text
            && let Some(s) = line.trim_start().strip_prefix('#')
        {
            let heading = s.trim_start_matches('#');
            if heading.starts_with(' ') {
                return (true, heading.trim_start());
            }
        }
        (false, line)
    })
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
fn tier(label: &'static str, content: Div, compact: bool) -> Div {
    div()
        .flex()
        .gap(px(6.))
        .when(compact, |d| d.flex_col())
        .py(px(12.))
        .border_t_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .w(px(98.))
                .flex_none()
                .text_color(rgb(DIM))
                .child(label),
        )
        .child(content.when(!compact, |d| d.flex_1()).min_w_0())
}

impl Workbench {
    pub(crate) fn doc_link(
        &self,
        doc: &SessionDocument,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let path = doc.path.clone();
        let title = doc
            .name
            .strip_prefix(&doc.id)
            .unwrap_or(&doc.name)
            .trim_start_matches('-')
            .trim_end_matches(".md")
            .replace('-', " ");
        control(path.clone(), doc.name.clone())
            .justify_start()
            .w_full()
            .when(!doc.id.is_empty(), |d| d.child(tag(&doc.id)))
            .child(div().min_w_0().truncate().child(title))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.popup = None;
                this.dispatch(Action::OpenDocument(path.clone(), None), cx)
            }))
    }
    pub(crate) fn documents(&self, cx: &mut Context<Self>) -> Div {
        let chrome = &self.view.chrome;
        let mut docs = column();
        for doc in &chrome.documents {
            docs = docs.child(self.doc_link(doc, cx));
        }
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
    pub(crate) fn overview(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let chrome = &self.view.chrome;
        let tree = &self.view.tree;
        let mut body = column()
            .id("overview")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.overview_scroll)
            .px(px(if compact { 16. } else { 22. }))
            .py(px(18.));
        if let Some(summary) = chrome
            .session_summary
            .as_ref()
            .filter(|s| !s.text.is_empty())
        {
            body = body.child(
                div()
                    .flex_none()
                    .text_size(px(16.))
                    .line_height(px(23.))
                    .font_weight(FontWeight::BOLD)
                    .child(summary.text.clone()),
            );
            if !summary.stage.is_empty() {
                body = body.child(
                    small()
                        .mt_1()
                        .child(format!("As of {}", sentence(&summary.stage))),
                );
            }
        }
        if !chrome.branch.is_empty() {
            body = body.child(
                small()
                    .mt_1()
                    .font_family(MONO)
                    .child(chrome.branch.clone()),
            );
        }
        body = body.child(div().h(px(14.)).flex_none());
        if let Some(brief) = chrome.session_brief.as_ref().filter(|b| !b.text.is_empty()) {
            let mut block = column()
                .flex_none()
                .py(px(12.))
                .gap(px(4.))
                .border_t_1()
                .border_color(rgb(LINE))
                .child(
                    control("brief", "Session brief")
                        .justify_start()
                        .px_0()
                        .aria_expanded(!self.brief_closed)
                        .child(icon(
                            if self.brief_closed {
                                Icon::Right
                            } else {
                                Icon::Down
                            },
                            DIM,
                        ))
                        .child("Brief")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.brief_closed = !this.brief_closed;
                            cx.notify();
                        })),
                );
            if !self.brief_closed {
                for (heading, line) in brief_lines(brief) {
                    block = block.child(
                        div()
                            .ml(px(20.))
                            .text_size(px(14.))
                            .line_height(px(21.))
                            .when(heading, |el| el.font_weight(FontWeight::BOLD))
                            .child(line.to_owned()),
                    );
                }
            }
            body = body.child(block);
        }
        if !chrome.todo_documents.is_empty() {
            let mut todos = column();
            for todo in &chrome.todo_documents {
                let path = todo.path.clone();
                todos = todos.child(
                    control(path.clone(), todo.title.clone())
                        .justify_start()
                        .child(todo.title.clone())
                        .child(icon(Icon::Todo, PEACH))
                        .child(todo.open.to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(Action::OpenDocument(path.clone(), None), cx)
                        })),
                );
            }
            body = body.child(tier("Todos", todos, compact).flex_none());
        }
        let mut agents = column().gap(px(8.));
        let mut previous = None;
        let mut runs = 0;
        for (depth, n) in hierarchy(&tree.nodes) {
            if previous != Some(&n.run) {
                previous = Some(&n.run);
                if runs > 0 {
                    agents = agents.child(small().pt_2().child("Previous run"));
                }
                runs += 1;
            }
            let name = if n.root {
                &tree.provider_label
            } else if !n.r#type.is_empty() {
                &n.r#type
            } else if !n.task_name.is_empty() {
                &n.task_name
            } else {
                &n.id
            };
            let (symbol, tone) = match n.state.as_str() {
                "working" | "waiting_agents" => (Icon::Working, TEAL),
                "failed" | "needs_you" => (Icon::Failed, RED),
                "done" | "ended" => (Icon::Done, GREEN),
                _ => (Icon::Tree, DIM),
            };
            let mut info = column()
                .gap(px(2.))
                .ml(px(depth.min(5) as f32 * 16.))
                .when(depth > 0, |d| {
                    d.pl(px(10.)).border_l_1().border_color(rgb(EDGE))
                })
                .child(
                    row()
                        .flex_wrap()
                        .child(icon(symbol, tone))
                        .child(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
                        .child(div().text_color(rgb(tone)).child(n.state.replace('_', " "))),
                );
            for detail in [&n.description, &n.reason, &n.tool, &n.target]
                .into_iter()
                .filter(|s| !s.is_empty())
            {
                info = info.child(small().pl(px(22.)).child(detail.clone()));
            }
            for doc in &n.documents {
                info = info.child(self.doc_link(doc, cx));
            }
            agents = agents.child(info);
        }
        if tree.nodes.is_empty() {
            agents = agents.child(small().child("No agent activity reported"));
        }
        if !tree.coverage.is_empty() {
            agents = agents.child(small().child(tree.coverage.clone()));
        }
        if !tree.profile_label.is_empty() {
            agents = agents.child(small().child(tree.profile_label.clone()));
        }
        body = body.child(tier("Agents", agents, compact).flex_none());
        if !chrome.repos.is_empty() {
            let mut repos = column().gap(px(6.));
            for repo in &chrome.repos {
                let editable = repo.role == "editing";
                let mut line = row()
                    .flex_wrap()
                    .child(if editable {
                        icon(Icon::Edit, GREEN)
                    } else {
                        icon(Icon::Lock, BLUE)
                    })
                    .child(div().flex_1().min_w(px(95.)).child(repo.name.clone()))
                    .child(small().child(changes(repo)));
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
            }
            body = body.child(tier("This session", repos, compact).flex_none());
        }
        body.child(tier("Documents", self.documents(cx), compact).flex_none())
    }
}
