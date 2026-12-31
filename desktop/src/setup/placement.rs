use super::{Input, request, text};
use crate::{
    session::Rpc,
    theme::*,
    ui::{Button, Control},
};
use gpui::{App, Context, Entity, Window, div, prelude::*, rgb};
use qrouton_rpc::v1::{self, placement_service_client::PlacementServiceClient};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
};

pub(crate) struct Placement {
    rpc: Rpc,
    manual: bool,
    choosing: bool,
    pub(crate) checking: bool,
    busy: bool,
    report: v1::PlacementView,
    selected: HashSet<String>,
    refreshing: bool,
    filter: Entity<Input>,
    error: Option<String>,
    finished: bool,
    /// How many sessions the last move took to their new folder.
    moved: usize,
}

const OLD_FOLDERS: &str = "You changed your thoughts folders, and these sessions still keep their documents in the old ones.";

fn known(root: &Option<v1::PlacementRoot>) -> Option<&str> {
    root.as_ref()
        .map(|r| r.path.as_str())
        .filter(|p| !p.is_empty())
}

fn sessions(n: usize) -> String {
    format!("{n} {}", if n == 1 { "session" } else { "sessions" })
}

/// The title and the line below it when a move leaves some sessions behind.
fn unmoved(left: &[v1::PlacementItem], moved: usize) -> (String, String) {
    let mut lead = Vec::new();
    if left.iter().all(|item| known(&item.from).is_some()) {
        let whose = if left.len() == 1 { "Its" } else { "Their" };
        lead.push(format!("{whose} documents are safe where they were."));
    }
    match moved {
        0 => (),
        1 => lead.push("The other one moved.".into()),
        n => lead.push(format!("The other {n} moved.")),
    }
    let title = format!("{} didn’t move", sessions(left.len()));
    (title, lead.join(" "))
}

/// The folder that every one of these sessions moves from, and the one it moves to.
fn only_pair(rows: &[v1::PlacementRow]) -> Option<(&str, &str)> {
    let pair = |row| {
        let row: &v1::PlacementRow = row;
        Some((known(&row.from)?, known(&row.to)?))
    };
    let first = pair(rows.first()?)?;
    rows.iter()
        .all(|row| pair(row) == Some(first))
        .then_some(first)
}

fn reason(item: &v1::PlacementItem) -> Cow<'_, str> {
    if item.state == "pending" {
        return "A move was interrupted. Restore access to both folders and restart qrouton."
            .into();
    }
    if item.both_exist
        && let Some(to) = known(&item.to)
    {
        return format!(
            "{to} already has a folder with this session’s name. Rename that folder, then move it from Settings."
        )
        .into();
    }
    let reason = match item.reason.as_str() {
        "agent-running" => "Its agent is running. Stop it, then reopen Settings.",
        "destination-missing" => "Create the destination folder or reconnect the drive.",
        "cross-device" => "The folders are on different disks. Choose folders on the same disk.",
        "link-broken" | "no-thoughts-link" => "Repair the link to this session’s thoughts folder.",
        "conflict" if item.both_exist => {
            "Rename the folder that already has this session’s name at the destination."
        }
        "conflict" => "Check both folders before you rename either. One may hold the only copy.",
        "outside-roots" => "Add the folder that holds these documents to your thoughts folders.",
        _ => &item.detail,
    };
    reason.into()
}

/// The sessions that a move left behind. Only a daemon that found both folders proves
/// that the documents are still in the old one, since a move can fail after it has taken them.
fn failed(rows: &[v1::PlacementRow], outcomes: &[v1::PlacementOutcome]) -> Vec<v1::PlacementItem> {
    rows.iter()
        .filter_map(|row| {
            let reply = outcomes.iter().find(|o| o.slug == row.slug);
            if reply.is_some_and(|o| o.result == "moved") {
                return None;
            }
            Some(v1::PlacementItem {
                slug: row.slug.clone(),
                name: row.name.clone(),
                from: row
                    .from
                    .clone()
                    .filter(|_| reply.is_some_and(|o| o.both_exist)),
                to: row.to.clone(),
                both_exist: reply.is_some_and(|o| o.both_exist),
                reason: reply.map(|o| o.result.clone()).unwrap_or_default(),
                detail: reply
                    .map(|o| o.detail.clone())
                    .unwrap_or_else(|| "Check the folders before retrying.".into()),
                ..Default::default()
            })
        })
        .collect()
}

fn retain_valid(
    selected: &mut HashSet<String>,
    previous: &v1::PlacementView,
    current: &v1::PlacementView,
) {
    selected.retain(|slug| {
        current
            .misplaced
            .iter()
            .any(|row| row.slug == *slug && previous.misplaced.contains(row))
    });
}

impl Placement {
    pub(crate) fn new(rpc: Rpc, manual: bool, cx: &mut Context<Self>) -> Self {
        let filter = text("Filter sessions", String::new(), cx);
        cx.observe(&filter, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            rpc,
            manual,
            choosing: false,
            checking: false,
            busy: false,
            report: Default::default(),
            selected: Default::default(),
            refreshing: false,
            filter,
            error: None,
            finished: false,
            moved: 0,
        };
        this.check(cx);
        this
    }
    pub(crate) fn rebind(&mut self, rpc: Rpc, cx: &mut Context<Self>) {
        self.rpc = rpc;
        self.busy = false;
        self.finished = false;
        self.refreshing |= !self.report.misplaced.is_empty();
        self.check(cx);
        cx.notify();
    }
    fn check(&mut self, cx: &mut Context<Self>) {
        self.checking = true;
        self.error = None;
        let manual = self.manual;
        request(
            cx,
            &self.rpc,
            move |rpc| async move {
                let mut client = PlacementServiceClient::new(rpc.channel);
                let id = rpc.identity;
                if manual {
                    client
                        .check(id.request(v1::PlacementServiceCheckRequest {}))
                        .await?;
                }
                let report = client
                    .report(id.request(v1::PlacementServiceReportRequest {}))
                    .await;
                if manual {
                    client
                        .close(id.request(v1::PlacementServiceCloseRequest {}))
                        .await?;
                }
                report?
                    .into_inner()
                    .view
                    .ok_or_else(|| tonic::Status::data_loss("No placement report returned."))
            },
            |this, r, _| {
                this.checking = false;
                match r {
                    Ok(view) => {
                        if this.refreshing {
                            retain_valid(&mut this.selected, &this.report, &view);
                        } else {
                            this.selected = view.misplaced.iter().map(|r| r.slug.clone()).collect();
                        }
                        this.refreshing = false;
                        this.report = view;
                    }
                    Err(e) => this.error = Some(e),
                }
            },
        );
    }
    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.manual {
            return;
        }
        self.busy = true;
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                PlacementServiceClient::new(rpc.channel)
                    .close(rpc.identity.request(v1::PlacementServiceCloseRequest {}))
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
        cx.notify()
    }
    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy
            || self.checking
            || self.refreshing
            || !self.rpc.active()
            || self.selected.is_empty()
            || !self.report.relaunch_note.is_empty()
        {
            return;
        }
        self.busy = true;
        self.error = None;
        let rows = self
            .report
            .misplaced
            .iter()
            .filter(|row| self.selected.contains(&row.slug))
            .cloned()
            .collect::<Vec<_>>();
        let slugs = rows.iter().map(|r| r.slug.clone()).collect();
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                Ok(PlacementServiceClient::new(rpc.channel)
                    .r#move(
                        rpc.identity
                            .request(v1::PlacementServiceMoveRequest { slugs }),
                    )
                    .await?
                    .into_inner()
                    .outcomes)
            },
            move |this, r, cx| {
                this.busy = false;
                match r {
                    Err(e) => this.error = Some(e),
                    Ok(outcomes) => {
                        let left = failed(&rows, &outcomes);
                        this.finished = true;
                        this.moved = rows.len() - left.len();
                        this.selected.clear();
                        this.report = v1::PlacementView {
                            skipped: left,
                            ..Default::default()
                        };
                        if this.report.skipped.is_empty() {
                            this.leave(cx)
                        }
                    }
                }
            },
        );
        cx.notify()
    }
    fn visible(&self, cx: &App) -> Vec<&v1::PlacementRow> {
        let search = self.filter.read(cx).text().trim().to_lowercase();
        self.report
            .misplaced
            .iter()
            .filter(|r| {
                r.name.to_lowercase().contains(&search) || r.slug.to_lowercase().contains(&search)
            })
            .collect()
    }
}

#[cfg(test)]
impl Placement {
    /// The second session is left behind, as its new folder already has one of that name.
    pub(super) fn sample_left(&mut self) {
        let row = self.report.misplaced.remove(1);
        let outcome = v1::PlacementOutcome {
            slug: row.slug.clone(),
            result: "conflict".into(),
            both_exist: true,
            ..Default::default()
        };
        self.report = v1::PlacementView {
            skipped: failed(&[row], &[outcome]),
            ..Default::default()
        };
        (self.finished, self.moved) = (true, 1);
    }

    pub(crate) fn sample_search(&mut self, search: &str, cx: &mut Context<Self>) {
        self.sample(20);
        self.choosing = !search.is_empty();
        self.filter
            .update(cx, |field, cx| field.set(search.into(), cx));
    }

    pub(super) fn sample(&mut self, count: usize) {
        let root = |path: &str| {
            Some(v1::PlacementRoot {
                id: path.into(),
                path: path.into(),
            })
        };
        self.checking = false;
        self.error = None;
        self.report.misplaced = ["Webhook retries", "Rotate staging keys"]
            .iter()
            .cycle()
            .take(count)
            .enumerate()
            .map(|(n, &name)| v1::PlacementRow {
                slug: format!("{name} {n}"),
                name: name.into(),
                from: root("~/qrouton/thoughts"),
                to: root("~/shared/thoughts"),
                ..Default::default()
            })
            .collect();
        self.selected = ["Webhook retries 0".to_owned()].into();
    }
}

impl Render for Placement {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = !self.report.relaunch_note.is_empty();
        let count = if self.refreshing {
            0
        } else {
            self.report.misplaced.len()
        };
        let blocked = self.report.skipped.len() + self.report.pending.len();
        let pair = only_pair(&self.report.misplaced).filter(|_| self.manual);
        let mut lead = None;
        let title = if self.checking {
            "Checking document folders…".into()
        } else if self.refreshing {
            "Couldn’t check document folders".into()
        } else if waiting {
            self.report.relaunch_note.clone()
        } else if self.finished && blocked > 0 {
            let (title, detail) = unmoved(&self.report.skipped, self.moved);
            lead = Some(detail).filter(|d| !d.is_empty());
            title
        } else if self.finished {
            "Documents moved.".into()
        } else if count > 0 {
            let n = sessions(count);
            if let Some((from, to)) = pair {
                let whose = if count == 1 { "Its" } else { "Their" };
                lead = Some(format!("{whose} documents are in {from}."));
                format!("Move documents from {n} to {to}?")
            } else if self.manual {
                format!("Move documents from {n}?")
            } else {
                // An interrupted move opens this too, whether or not a folder changed.
                lead = self.report.pending.is_empty().then(|| OLD_FOLDERS.into());
                format!("Move documents for {n}?")
            }
        } else if blocked > 0 {
            "Some documents can’t move yet.".into()
        } else if self.error.is_some() {
            "Couldn’t check document folders".into()
        } else {
            "All documents are in the right folder.".into()
        };
        if self.manual
            && !waiting
            && !self.checking
            && !self.refreshing
            && self.error.is_none()
            && !self.finished
            && blocked == 0
            && count == 0
        {
            return div();
        }
        let mut root = column()
            .gap(units(12.))
            .when(!self.manual, |d| {
                d.max_h_full().child(
                    column()
                        .flex_none()
                        .gap(units(GAP))
                        .child(tight(heading(DIALOG_TITLE)).child(title.clone()))
                        .children(lead.clone().map(|lead| secondary().child(lead))),
                )
            })
            .when(self.manual, |d| {
                d.flex_none()
                    .p(units(14.))
                    .bg(rgb(RAISED))
                    .rounded(units(RADIUS))
                    .child(
                        row()
                            .items_start()
                            .child(icon(Icon::Doc, DIM).mt(units(1.)))
                            .child(
                                column()
                                    .flex_1()
                                    .child(title)
                                    .children(lead.map(|lead| small().child(lead))),
                            ),
                    )
            });
        if let Some(error) = self.error.clone() {
            root = root.child(div().text_color(rgb(DANGER_ON_KEY)).child(error));
            if !self.finished && count == 0 {
                root = root.child(
                    row().child(
                        Control::button("retry-placement", "Retry", Button::Neutral)
                            .on_activate(cx.listener(|this, _, _, cx| this.check(cx))),
                    ),
                );
            }
        }
        if !waiting && !self.checking && !self.refreshing {
            let visible = self.visible(cx);
            if count > 8 && (!self.manual || self.choosing) {
                let slugs = visible
                    .iter()
                    .map(|row| row.slug.clone())
                    .collect::<Vec<_>>();
                let all = slugs.iter().all(|slug| self.selected.contains(slug));
                let every = Control::button(
                    "toggle-all",
                    if all { "Clear selection" } else { "Select all" },
                    Button::Neutral,
                );
                let found = !slugs.is_empty();
                let every = every.on_activate(cx.listener(move |this, _, _, cx| {
                    if this.busy {
                        return;
                    }
                    for slug in &slugs {
                        if all {
                            this.selected.remove(slug);
                        } else {
                            this.selected.insert(slug.clone());
                        }
                    }
                    cx.notify()
                }));
                root = root.child(
                    row()
                        .child(self.filter.clone())
                        .children(found.then_some(every)),
                );
            }
            let unmatched = count > 0 && visible.is_empty();
            let mut groups = BTreeMap::new();
            for row in visible {
                if let Some(to) = &row.to {
                    let from = known(&row.from).filter(|_| self.manual);
                    groups
                        .entry((&to.path, &to.id, row.leaving, from))
                        .or_insert_with(Vec::new)
                        .push(row)
                }
            }
            let mut list = column()
                .id("placements")
                .max_h(units(400.))
                .overflow_y_scroll()
                .gap(units(16.))
                .when(unmatched, |d| {
                    d.child(secondary().child("No sessions match"))
                });
            for ((path, id, leaving, from), rows) in groups {
                let name = match from {
                    Some(from) => format!("Move from {from} to {path}"),
                    None => format!("Move to {path}"),
                };
                let mut group = column()
                    .flex_none()
                    .gap(units(4.))
                    .when(pair.is_none(), |d| d.child(mono(div()).child(name)));
                if id != "default" {
                    group = group.child(secondary().child(
                        "Everyone who syncs this folder will be able to read these documents.",
                    ))
                }
                if leaving {
                    group=group.child(secondary().child("They’ll stop being shared in the old folder. Syncing usually deletes teammates’ copies too."))
                }
                if self.manual && !self.choosing {
                    list = list.child(group);
                    continue;
                }
                for item in rows {
                    let slug = item.slug.clone();
                    let selected = self.selected.contains(&slug);
                    let toggle =
                        Control::checkbox_row(format!("move-{slug}"), item.name.clone(), selected);
                    group = group.child(if self.busy || !self.rpc.active() {
                        toggle.disabled()
                    } else {
                        toggle.on_activate(cx.listener(move |this, _, _, cx| {
                            if this.busy
                                || this.checking
                                || this.refreshing
                                || !this.rpc.active()
                                || !this
                                    .report
                                    .misplaced
                                    .iter()
                                    .any(|r| r.slug == slug && r.to.is_some())
                            {
                                return;
                            }
                            if !this.selected.remove(&slug) {
                                this.selected.insert(slug.clone());
                            }
                            cx.notify()
                        }))
                    });
                }
                list = list.child(group)
            }
            if blocked > 0 {
                let mut groups = BTreeMap::new();
                for item in self.report.skipped.iter().chain(&self.report.pending) {
                    let from = known(&item.from).filter(|_| self.finished);
                    groups.entry(from).or_insert_with(Vec::new).push(item)
                }
                for (from, items) in groups {
                    let name = match from {
                        Some(from) => format!("Still in {from}"),
                        None => "Can’t move yet".into(),
                    };
                    list = list
                        .child(heading(SESSION).flex_none().child(name))
                        .children(items.into_iter().map(|item| {
                            column()
                                .flex_none()
                                .p(units(10.))
                                .bg(rgb(WELL))
                                .child(item.name.clone())
                                .child(secondary().child(reason(item).into_owned()))
                        }))
                }
            }
            root = root.child(list)
        }
        let mut actions = row()
            .flex_none()
            .flex_wrap()
            .gap(units(8.))
            .when(!self.manual, |d| d.justify_end());
        if !self.manual {
            actions = actions.child(
                Control::button(
                    "leave-documents",
                    if count == 0 || waiting {
                        "Done"
                    } else {
                        crate::strings::prefs::LEAVE
                    },
                    Button::Neutral,
                )
                .on_activate(cx.listener(|this, _, _, cx| this.leave(cx))),
            )
        }
        if count > 0 && !waiting {
            let n = self.selected.len();
            let move_button = Control::button(
                "move-documents",
                format!("Move {}", sessions(n)),
                if self.manual {
                    Button::Neutral
                } else {
                    Button::Primary
                },
            );
            actions = actions.child(if n == 0 {
                move_button.disabled()
            } else if self.busy {
                move_button.busy()
            } else {
                move_button.on_activate(cx.listener(|this, _, _, cx| this.apply(cx)))
            })
        }
        if self.manual && count > 0 && !waiting && !self.busy {
            if !self.choosing {
                actions = actions.child(
                    Control::button(
                        "choose-documents",
                        crate::strings::prefs::CHOOSE_SESSIONS,
                        Button::Neutral,
                    )
                    .on_activate(cx.listener(|this, _, _, cx| {
                        this.choosing = true;
                        cx.notify()
                    })),
                )
            }
            actions = actions.child(
                Control::button(
                    "leave-documents",
                    crate::strings::prefs::LEAVE,
                    Button::Neutral,
                )
                .on_activate(cx.listener(|this, _, _, cx| {
                    if !this.busy {
                        this.report.misplaced.clear();
                        this.selected.clear();
                        cx.notify()
                    }
                })),
            )
        }
        root.child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reconnect_drops_moved_and_changed_rows_without_selecting_new_ones() {
        let view = |rows: &[(&str, &str)]| v1::PlacementView {
            misplaced: rows
                .iter()
                .map(|(slug, from)| v1::PlacementRow {
                    slug: slug.to_string(),
                    from: Some(v1::PlacementRoot {
                        path: from.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut selected = HashSet::from(["stay".into(), "moved".into(), "changed".into()]);
        retain_valid(
            &mut selected,
            &view(&[
                ("stay", "a"),
                ("skip", "a"),
                ("moved", "a"),
                ("changed", "a"),
            ]),
            &view(&[("stay", "a"), ("skip", "a"), ("new", "a"), ("changed", "b")]),
        );
        assert_eq!(selected, HashSet::from(["stay".into()]));
    }

    #[test]
    fn partial_move_keeps_only_refused_or_unconfirmed_documents() {
        let rows = ["a", "b", "c"].map(|s| v1::PlacementRow {
            slug: s.into(),
            ..Default::default()
        });
        let outcomes =
            [("a", "moved"), ("b", "conflict")].map(|(slug, result)| v1::PlacementOutcome {
                slug: slug.into(),
                result: result.into(),
                both_exist: result == "conflict",
                ..Default::default()
            });
        let left = failed(&rows, &outcomes);
        assert_eq!(
            left.iter().map(|r| r.slug.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert!(reason(&left[0]).contains("Rename"));
    }

    // Catches a dialog that hides that the rest moved, or where the unmoved documents are.
    #[test]
    fn a_partial_move_says_what_moved_and_where_the_rest_is() {
        let root = |path: &str| {
            Some(v1::PlacementRoot {
                path: path.into(),
                ..Default::default()
            })
        };
        let left = |n: usize| {
            let item = v1::PlacementItem {
                from: root("~/old"),
                ..Default::default()
            };
            vec![item; n]
        };
        for (n, moved, title, lead) in [
            (
                1,
                1,
                "1 session didn’t move",
                "Its documents are safe where they were. The other one moved.",
            ),
            (
                2,
                3,
                "2 sessions didn’t move",
                "Their documents are safe where they were. The other 3 moved.",
            ),
            (
                2,
                0,
                "2 sessions didn’t move",
                "Their documents are safe where they were.",
            ),
        ] {
            assert_eq!(unmoved(&left(n), moved), (title.into(), lead.into()));
        }
        let row = v1::PlacementRow {
            slug: "a".into(),
            from: root("~/old"),
            to: root("~/new"),
            ..Default::default()
        };
        let clash = v1::PlacementOutcome {
            slug: "a".into(),
            result: "conflict".into(),
            both_exist: true,
            ..Default::default()
        };
        // An older daemon says conflict without confirming the old folder.
        let mut legacy = clash.clone();
        legacy.both_exist = false;
        let doubt = failed(&[row.clone()], &[legacy]);
        assert_eq!(known(&doubt[0].from), None);
        assert_eq!(unmoved(&doubt, 0).1, "");
        assert_eq!(
            reason(&doubt[0]),
            "Check both folders before you rename either. One may hold the only copy."
        );
        let mut unsure = clash.clone();
        unsure.both_exist = false;
        (unsure.result, unsure.detail) = ("failed".into(), "relink: denied".into());
        let lost = failed(&[row.clone()], &[unsure]);
        assert_eq!(known(&lost[0].from), None);
        assert_eq!(unmoved(&lost, 1).1, "The other one moved.");
        assert_eq!(reason(&lost[0]), "relink: denied");
        let mut left = failed(&[row], &[clash]).remove(0);
        assert_eq!(known(&left.from), Some("~/old"));
        assert_eq!(
            reason(&left),
            "~/new already has a folder with this session’s name. Rename that folder, then move it from Settings."
        );
        left.to = None;
        assert_eq!(
            reason(&left),
            "Rename the folder that already has this session’s name at the destination."
        );
    }

    // Catches a title that names one folder while some sessions go to another.
    #[test]
    fn only_sessions_that_share_both_folders_name_them_in_the_title() {
        let root = |path: &str| {
            Some(v1::PlacementRoot {
                path: path.into(),
                ..Default::default()
            })
        };
        let row = |from: &str, to: &str| v1::PlacementRow {
            from: root(from),
            to: root(to),
            ..Default::default()
        };
        let same = [row("a", "b"), row("a", "b")];
        assert_eq!(only_pair(&same), Some(("a", "b")));
        assert_eq!(only_pair(&[row("a", "b"), row("a", "c")]), None);
        assert_eq!(only_pair(&[row("a", "b"), row("c", "b")]), None);
        assert_eq!(only_pair(&[row("", "b")]), None);
    }
}
