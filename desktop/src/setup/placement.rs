use super::{Input, request, text};
use crate::{
    session::Rpc,
    theme::*,
    ui::{Button, Control},
};
use gpui::{App, Context, Entity, Window, div, prelude::*, rgb};
use qrouton_rpc::v1::{self, placement_service_client::PlacementServiceClient};
use std::collections::{BTreeMap, HashSet};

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
}

fn reason(item: &v1::PlacementItem) -> &str {
    if item.state == "pending" {
        return "A move was interrupted. Restore access to both folders and restart qrouton.";
    }
    match item.reason.as_str() {
        "agent-running" => "Its agent is running. Stop it, then reopen Settings.",
        "destination-missing" => "Create the destination folder or reconnect the drive.",
        "cross-device" => "The folders are on different disks. Choose folders on the same disk.",
        "link-broken" | "no-thoughts-link" => "Repair the link to this session’s thoughts folder.",
        "conflict" => "Rename the folder that already has this session’s name at the destination.",
        "outside-roots" => "Add the folder that holds these documents to your thoughts folders.",
        _ => &item.detail,
    }
}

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
                from: row.from.clone(),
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
    pub(super) fn sample(&mut self) {
        let root = |path: &str| {
            Some(v1::PlacementRoot {
                id: path.into(),
                path: path.into(),
            })
        };
        self.checking = false;
        self.report.misplaced = ["Webhook retries", "Rotate staging keys"]
            .map(|name| v1::PlacementRow {
                slug: name.into(),
                name: name.into(),
                from: root("~/qrouton/thoughts"),
                to: root("~/shared/thoughts"),
                ..Default::default()
            })
            .to_vec();
        self.selected = ["Webhook retries".to_owned()].into();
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
        let title = if self.checking {
            "Checking document folders…".into()
        } else if self.refreshing {
            "Couldn’t check document folders".into()
        } else if waiting {
            self.report.relaunch_note.clone()
        } else if self.finished && blocked > 0 {
            "Nothing was lost. These documents stayed where they were.".into()
        } else if self.finished {
            "Documents moved.".into()
        } else if count > 0 {
            format!(
                "Move documents for {count} {}?",
                if count == 1 { "session" } else { "sessions" }
            )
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
                d.max_h_full()
                    .child(tight(heading(DIALOG_TITLE)).child(title.clone()))
            })
            .when(self.manual, |d| {
                d.flex_none()
                    .p(units(14.))
                    .bg(rgb(RAISED))
                    .rounded(units(RADIUS))
                    .child(row().child(icon(Icon::Doc, DIM)).child(title))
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
                root = root.child(
                    row().child(self.filter.clone()).child(
                        Control::button(
                            "toggle-all",
                            if all { "Clear selection" } else { "Select all" },
                            Button::Neutral,
                        )
                        .on_activate(cx.listener(move |this, _, _, cx| {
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
                        })),
                    ),
                );
            }
            let mut groups = BTreeMap::new();
            for row in visible {
                if let Some(to) = &row.to {
                    groups
                        .entry((&to.path, &to.id, row.leaving))
                        .or_insert_with(Vec::new)
                        .push(row)
                }
            }
            let mut list = column()
                .id("placements")
                .max_h(units(400.))
                .overflow_y_scroll()
                .gap(units(16.));
            for ((path, id, leaving), rows) in groups {
                let mut group = column()
                    .flex_none()
                    .gap(units(4.))
                    .child(mono(div()).child(format!("Move to {path}")));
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
                list = list.child(heading(SESSION).child("Can’t move yet"));
                for item in self.report.skipped.iter().chain(&self.report.pending) {
                    list = list.child(
                        column()
                            .flex_none()
                            .p(units(10.))
                            .bg(rgb(WELL))
                            .child(item.name.clone())
                            .child(secondary().child(reason(item).to_owned())),
                    )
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
                format!("Move {n} {}", if n == 1 { "session" } else { "sessions" }),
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
                ..Default::default()
            });
        let left = failed(&rows, &outcomes);
        assert_eq!(
            left.iter().map(|r| r.slug.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert!(reason(&left[0]).contains("Rename"));
    }
}
