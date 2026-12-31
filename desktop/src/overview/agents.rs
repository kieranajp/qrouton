use crate::{
    session::View,
    theme::{DIM, GREEN, PLAN, RESEARCH},
};
use qrouton_rpc::v1::AgentNode;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) enum Stage {
    Research,
    Plan,
    Implementation,
    Other,
}

impl Stage {
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "research" => Some(Self::Research),
            "plan" => Some(Self::Plan),
            "implement" => Some(Self::Implementation),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Research => "Research",
            Self::Plan => "Plan",
            Self::Implementation => "Implementation",
            Self::Other => "Other",
        }
    }

    pub(crate) fn color(self) -> u32 {
        match self {
            Self::Research => RESEARCH,
            Self::Plan => PLAN,
            Self::Implementation => GREEN,
            Self::Other => DIM,
        }
    }
}

#[derive(Default)]
pub(crate) struct Model {
    pub runs: Vec<Run>,
}

pub(crate) struct Run {
    pub id: String,
    pub root: Option<usize>,
    pub finished: usize,
    pub groups: Vec<Group>,
}

pub(crate) struct Group {
    pub stage: Stage,
    pub current: bool,
    pub rows: Vec<usize>,
}

impl Model {
    pub(crate) fn new(view: &View) -> Self {
        let nodes = &view.tree.nodes;
        let mut index = HashMap::new();
        for (i, node) in nodes.iter().enumerate() {
            index.entry((&node.run, &node.id)).or_insert(i);
        }
        let live = view.chrome.stages_live.as_ref().and_then(|s| {
            if s.implement {
                Some(Stage::Implementation)
            } else if s.plan {
                Some(Stage::Plan)
            } else {
                s.research.then_some(Stage::Research)
            }
        });
        let summary = view
            .chrome
            .session_summary
            .as_ref()
            .and_then(|s| Stage::parse(&s.stage));
        let ordered = super::hierarchy(nodes);
        let mut runs = Vec::new();
        for run in ordered.chunk_by(|a, b| a.1.run == b.1.run) {
            let id = run[0].1.run.clone();
            let mut root = None;
            let mut latest = None;
            let mut finished = 0;
            let mut groups = BTreeMap::<Stage, Vec<usize>>::new();
            for (_, node) in run {
                let i = index[&(&node.run, &node.id)];
                if node.root {
                    root = Some(i);
                    continue;
                }
                if matches!(node.state.as_str(), "done" | "failed" | "ended") {
                    finished += 1;
                }
                if let (Some(stage), Some(start)) =
                    (Stage::parse(&node.stage), timestamp(node.started))
                {
                    latest = latest.max(Some((start, Reverse(i), stage)));
                }
                let mut ancestor = *node;
                let mut stage = Stage::Other;
                // A parent cycle cannot contain more distinct agents than the run.
                for _ in 0..run.len() {
                    if let Some(explicit) = Stage::parse(&ancestor.stage) {
                        stage = explicit;
                        break;
                    }
                    if ancestor.parent.is_empty() {
                        break;
                    }
                    let Some(&parent) = index.get(&(&node.run, &ancestor.parent)) else {
                        break;
                    };
                    ancestor = &nodes[parent];
                }
                groups.entry(stage).or_default().push(i);
            }
            let current = live
                .or(summary)
                .or_else(|| latest.map(|(_, _, stage)| stage));
            let groups = groups
                .into_iter()
                .map(|(stage, mut rows)| {
                    rows.sort_by_key(|&i| (Reverse(timestamp(nodes[i].started)), i));
                    Group {
                        stage,
                        current: runs.is_empty() && Some(stage) == current,
                        rows,
                    }
                })
                .collect();
            runs.push(Run {
                id,
                root,
                finished,
                groups,
            });
        }
        Self { runs }
    }
}

fn timestamp(value: Option<prost_types::Timestamp>) -> Option<SystemTime> {
    let stamp = value?;
    if !(1..=253_402_300_799).contains(&stamp.seconds) || !(0..1_000_000_000).contains(&stamp.nanos)
    {
        return None;
    }
    stamp.try_into().ok()
}

fn elapsed(node: &AgentNode, now: SystemTime) -> Option<Duration> {
    let start = timestamp(node.started)?;
    let end = if node.finished.is_some() {
        timestamp(node.finished)?
    } else if matches!(
        node.state.as_str(),
        "working" | "waiting_agents" | "needs_you" | "your_turn" | "waiting"
    ) {
        now
    } else {
        return None;
    };
    end.duration_since(start).ok().filter(|d| !d.is_zero())
}

fn display(value: Duration, total: bool) -> String {
    let secs = value.as_secs();
    match secs {
        0 => "<1s".into(),
        1..60 => format!("{secs}s"),
        60..3600 if total => format!("{}m", secs / 60),
        60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs / 60 % 60),
    }
}

pub(crate) fn duration(node: &AgentNode, now: SystemTime) -> String {
    elapsed(node, now)
        .map(|d| display(d, false))
        .unwrap_or_default()
}

/// How many tokens an agent used, or nothing until its runner says.
pub(crate) fn tokens(used: i32) -> String {
    match used {
        ..1 => String::new(),
        1 => "1 token".into(),
        ..1_000 => format!("{used} tokens"),
        ..999_500 => format!("{:.0}k tokens", f64::from(used) / 1e3),
        _ => format!("{:.1}m tokens", f64::from(used) / 1e6),
    }
}

/// Whether the agent is working and its time still shows seconds.
pub(crate) fn counts_seconds(node: &AgentNode, now: SystemTime) -> bool {
    node.state == "working"
        && node.finished.is_none()
        && timestamp(node.started)
            .is_some_and(|start| now.duration_since(start).unwrap_or_default().as_secs() < 3600)
}

impl Group {
    pub(crate) fn duration(&self, nodes: &[AgentNode], now: SystemTime) -> String {
        let mut partial = false;
        let mut total = Duration::ZERO;
        for &i in &self.rows {
            if let Some(interval) = elapsed(&nodes[i], now) {
                total += interval;
            } else {
                partial = true;
            }
        }
        if total.is_zero() {
            return String::new();
        }
        let mut text = display(total, true);
        if partial {
            text.push_str(" (partial)");
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn node(id: &str, parent: &str, stage: &str, start: u64) -> AgentNode {
        AgentNode {
            id: id.into(),
            run: "current".into(),
            root: parent.is_empty(),
            parent: parent.into(),
            stage: stage.into(),
            state: "done".into(),
            started: Some((UNIX_EPOCH + Duration::from_secs(start)).into()),
            ..Default::default()
        }
    }

    // Catches a runner that reports no tokens reading as one that used none.
    #[test]
    fn tokens_are_short_and_absent_when_unknown() {
        for (used, want) in [
            (0, ""),
            (1, "1 token"),
            (912, "912 tokens"),
            (42_191, "42k tokens"),
            (912_400, "912k tokens"),
            (999_700, "1.0m tokens"),
        ] {
            assert_eq!(tokens(used), want);
        }
    }

    #[test]
    fn current_stage_uses_live_then_summary_then_latest_lead_and_keeps_stable_newest_rows() {
        let mut view = View::default();
        let nodes = &mut view.tree.nodes;
        nodes.push(node("root", "", "", 1));
        for (stage, count) in [("research", 1), ("plan", 6), ("implement", 13)] {
            nodes.push(node(stage, "root", stage, nodes.len() as u64));
            for i in 1..count {
                nodes.push(node(&format!("{stage}-{i}"), stage, "", 100 + i / 2));
            }
        }
        let model = Model::new(&view);
        let run = &model.runs[0];
        assert_eq!((run.root, run.finished), (Some(0), 20));
        assert_eq!(
            run.groups.iter().map(|g| g.rows.len()).collect::<Vec<_>>(),
            [1, 6, 13]
        );
        let implementation = &run.groups[2];
        assert!(implementation.current);
        let (shown, hidden) = implementation.rows.split_at(5);
        assert_eq!(shown, [20, 18, 19, 16, 17]);
        assert_eq!(hidden.len(), 8);
        view.chrome.session_summary.get_or_insert_default().stage = "plan".into();
        assert!(Model::new(&view).runs[0].groups[1].current);
        view.chrome.stages_live.get_or_insert_default().research = true;
        let model = Model::new(&view);
        assert!(model.runs[0].groups[0].current);
        assert!(!model.runs[0].groups[1].current);
    }

    #[test]
    fn nearest_stage_stays_in_its_run_and_cycles_and_orphans_go_to_other() {
        let mut view = View::default();
        let mut old = node("lead", "root", "plan", 1);
        old.run = "previous".into();
        let mut root = node("root", "", "", 2);
        root.state = "working".into();
        view.tree.nodes = vec![
            old,
            root,
            node("lead", "root", "research", 3),
            node("child", "lead", "", 4),
            node("nested", "lead", "implement", 5),
            node("worker", "nested", "", 6),
            node("a", "b", "", 7),
            node("b", "a", "", 8),
            node("orphan", "missing", "unknown", 9),
        ];
        let model = Model::new(&view);
        let run = &model.runs[0];
        assert_eq!(run.id, "current");
        assert_eq!(run.finished, 7);
        assert_eq!(run.groups[0].rows, [3, 2]);
        assert_eq!(run.groups[1].rows, [5, 4]);
        assert_eq!(run.groups[2].stage, Stage::Other);
        assert_eq!(run.groups[2].rows, [8, 7, 6]);
        let previous = &model.runs[1].groups[0];
        assert_eq!(previous.stage, Stage::Plan);
        assert_eq!(previous.rows, [0]);
        assert!(!previous.current);
    }

    #[test]
    fn summed_time_counts_overlap_and_flags_missing_or_invalid_intervals() {
        let now = UNIX_EPOCH + Duration::from_secs(130);
        let mut nodes = vec![node("a", "root", "plan", 10), node("b", "root", "plan", 20)];
        nodes[0].finished = Some((UNIX_EPOCH + Duration::from_secs(120)).into());
        nodes[1].state = "working".into();
        let group = Group {
            stage: Stage::Plan,
            current: true,
            rows: vec![0, 1],
        };
        assert_eq!(duration(&nodes[0], now), "1m 50s");
        assert_eq!(group.duration(&nodes, now), "3m");
        nodes[1].state = "done".into();
        assert!(duration(&nodes[1], now).is_empty());
        assert_eq!(group.duration(&nodes, now), "1m (partial)");
        nodes[0].finished = Some((UNIX_EPOCH + Duration::from_secs(9)).into());
        assert!(group.duration(&nodes, now).is_empty());
        nodes[0].started = None;
        nodes[1].state = "unknown".into();
        assert!(group.duration(&nodes, now).is_empty());
    }
}
