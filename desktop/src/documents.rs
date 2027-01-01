use crate::{
    commands::{Intent, Layer, Popup, SubmenuKind},
    tabs::listed_title,
    theme::*,
    ui::{self, Control, TabIcon, Tip as _},
    window::Workbench,
};
use gpui::{Context, Div, Role, prelude::*};
use qrouton_rpc::v1::{ChromeFields, Gallery, RepositoryDocuments, SessionDocument};
use std::time::SystemTime;

const GALLERIES: &str = "Galleries";

/// Headings with the documents under each.
type Groups<'a> = Vec<(String, Vec<&'a SessionDocument>)>;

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
        0..60 => "0m".into(),
        60..3600 => format!("{}m", elapsed / 60),
        3600..86400 => format!("{}h", elapsed / 3600),
        _ => format!("{}d", elapsed / 86400),
    })
}

pub(crate) fn repository_key<'a>(
    all: &[RepositoryDocuments],
    repo: &'a RepositoryDocuments,
) -> &'a str {
    if all.iter().filter(|r| r.name == repo.name).nth(1).is_some()
        && let Some(doc) = repo.documents.first()
    {
        return doc
            .path
            .split_once("/thoughts/")
            .map_or(doc.path.as_str(), |(dir, _)| dir.trim_start_matches("src/"));
    }
    &repo.name
}

/// Whether the Documents menu still has the row a submenu opened from.
pub(crate) fn has_submenu(chrome: &ChromeFields, kind: &SubmenuKind) -> bool {
    match kind {
        SubmenuKind::Galleries => !chrome.galleries.is_empty(),
        SubmenuKind::Repository(name) => {
            let all = &chrome.repository_documents;
            all.iter()
                .any(|r| !r.documents.is_empty() && repository_key(all, r) == name)
        }
        SubmenuKind::Profiles => false,
    }
}

pub(crate) fn document_groups<'a>(
    docs: impl IntoIterator<Item = &'a SessionDocument>,
) -> Groups<'a> {
    let mut groups = DOCUMENT_TYPES.map(|(_, heading, _, _)| (heading.to_owned(), Vec::new()));
    for doc in docs {
        groups[document_type(&doc.kind, &doc.id)].1.push(doc);
    }
    for (heading, rows) in &mut groups {
        if matches!(heading.as_str(), "Slides" | "Notes") {
            rows.sort_by_key(|doc| std::cmp::Reverse(doc.at.map(|at| (at.seconds, at.nanos))));
        } else {
            rows.sort_by_key(|doc| {
                std::cmp::Reverse(doc.id.get(1..).and_then(|n| n.parse::<u64>().ok()))
            });
        }
    }
    groups
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

pub(crate) fn count(documents: &[SessionDocument], repositories: &[RepositoryDocuments]) -> usize {
    documents.len()
        + repositories
            .iter()
            .map(|r| r.documents.len())
            .sum::<usize>()
}

fn row_contents(control: Control, doc: &SessionDocument, title: String) -> Control {
    let age = document_age(doc.at, SystemTime::now());
    let mark = TabIcon::document(&doc.kind, &doc.id);
    control.content(|el| {
        el.child(
            mark.render(true)
                .debug_selector(|| format!("document-tag-{}", doc.id)),
        )
        .child(ui::menu_label(title.clone()).debug_selector(|| format!("document-title-{title}")))
        .when_some(age, |el, age| {
            el.aria_description(age.clone()).child(ui::menu_meta(age))
        })
    })
}

fn row_id(doc: &SessionDocument) -> String {
    format!("document-{}", doc.path)
}

/// A document's row outside a menu.
pub(crate) fn link(doc: &SessionDocument, title: String) -> Control {
    let tip = title.clone();
    let control = Control::feature(row_id(doc), title.clone()).content(|el| {
        el.w_full()
            .justify_start()
            .px(units(MENU_INSET))
            .gap(units(10.))
            .h(units(MENU_ROW))
            .tip(tip)
    });
    row_contents(control, doc, title)
}

fn group_heading(i: usize, heading: String) -> impl IntoElement {
    ui::menu_heading(i, heading.clone())
        .id(format!("group-{heading}"))
        .role(Role::Heading)
        .aria_label(heading)
}

/// The start of a menu row that leads with an icon.
fn glyph(glyph: Icon) -> Div {
    let ink = if matches!(glyph, Icon::Gallery) {
        GALLERY
    } else {
        DIM
    };
    row()
        .w(units(MARK_COLUMN))
        .flex_none()
        .justify_center()
        .child(icon(glyph, ink).size(units(15.)))
}

/// Draws each group's heading above its rows. `row` also gets the group's position.
pub(crate) fn grouped(groups: Groups, row: impl Fn(usize, &SessionDocument) -> ui::Action) -> Div {
    let mut body = column().flex_none();
    for (i, (heading, docs)) in groups.into_iter().enumerate() {
        body = body
            .child(group_heading(i, heading))
            .children(docs.into_iter().map(|doc| row(i, doc)));
    }
    body
}

impl Workbench {
    pub(crate) fn document_count(&self) -> usize {
        let chrome = &self.view.chrome;
        count(&chrome.documents, &chrome.repository_documents)
    }

    /// Everything the Documents menu can open.
    pub(crate) fn listed_count(&self) -> usize {
        self.document_count() + self.view.chrome.galleries.len()
    }

    fn matching_galleries(&self) -> Vec<&Gallery> {
        let query = &self.menu_query;
        let galleries = self.view.chrome.galleries.iter();
        galleries
            .filter(|g| g.name.to_lowercase().contains(query))
            .collect()
    }

    fn matching_documents(&self) -> Groups<'_> {
        let chrome = &self.view.chrome;
        let query = &self.menu_query;
        document_groups(
            chrome
                .documents
                .iter()
                .chain(
                    chrome
                        .repository_documents
                        .iter()
                        .filter(|_| !query.is_empty())
                        .flat_map(|r| &r.documents),
                )
                .filter(|doc| {
                    query.is_empty()
                        || format!("{} {}", doc.id, listed_title(&self.view, doc))
                            .to_lowercase()
                            .contains(query)
                }),
        )
    }

    pub(crate) fn first_document(&self) -> Option<Intent> {
        let groups = self.matching_documents();
        let doc = groups.first().and_then(|(_, docs)| docs.first());
        doc.map(|doc| Intent::Open(doc.path.clone())).or_else(|| {
            let galleries = self.matching_galleries();
            let gallery = galleries.first()?;
            Some(Intent::OpenGallery(gallery.folder.clone()))
        })
    }

    fn gallery_item(&self, gallery: &Gallery, cx: &Context<Self>) -> ui::Action {
        let Gallery {
            name,
            folder,
            count,
        } = gallery;
        let tabs = &self.view.surfaces.tabs;
        let selected = self
            .view
            .selected_tab()
            .is_some_and(|id| tabs.iter().any(|t| t.id == id && t.gallery == *folder));
        let control = Control::menu_row(format!("gallery-{folder}"), name.clone())
            .selected(selected)
            .content(|el| {
                let count = count.to_string();
                el.aria_description(count.clone())
                    .child(glyph(Icon::Gallery))
                    .child(ui::menu_label(name.clone()))
                    .child(ui::menu_meta(count))
            });
        self.bind_in(
            Layer::Menu,
            control,
            Intent::OpenGallery(folder.clone()),
            cx,
        )
    }

    fn menu_item(
        &self,
        doc: &SessionDocument,
        repo: Option<&str>,
        cx: &Context<Self>,
    ) -> ui::Action {
        let title = listed_title(&self.view, doc);
        let selected = self.view.selected_tab().is_some_and(|id| {
            self.view
                .documents
                .get(id)
                .is_some_and(|d| d.source == doc.path || d.path == doc.path)
                || self
                    .view
                    .surfaces
                    .tabs
                    .iter()
                    .any(|t| t.id == id && !doc.path.is_empty() && t.source == doc.path)
        });
        let control = Control::menu_row(row_id(doc), title.clone()).selected(selected);
        let action = match repo {
            Some(name) => Intent::RepositoryDocument(name.into(), doc.path.clone()),
            None => Intent::Open(doc.path.clone()),
        };
        self.bind_in(Layer::Menu, row_contents(control, doc, title), action, cx)
    }

    fn menu_groups(
        &self,
        groups: Groups,
        galleries: &[&Gallery],
        repo: Option<&str>,
        cx: &Context<Self>,
    ) -> Div {
        let mut sticky = Vec::new();
        let mut offset = 0.;
        for (i, (heading, docs)) in groups.iter().enumerate() {
            sticky.push((offset, heading.clone()));
            offset += ui::heading_height(i) + docs.len() as f32 * MENU_ROW;
        }
        let last = groups.len();
        if !galleries.is_empty() {
            sticky.push((offset, GALLERIES.into()));
        }
        let scroll = repo
            .and_then(|_| self.popup.as_ref()?.child())
            .map_or(&self.menu_scroll, |c| &c.scroll);
        grouped(groups, |i, doc| {
            self.menu_item(doc, repo, cx)
                .below_heading(ui::heading_height(i))
        })
        .when(!galleries.is_empty(), |body| {
            body.child(group_heading(last, GALLERIES.into()))
                .children(galleries.iter().map(|gallery| {
                    self.gallery_item(gallery, cx)
                        .below_heading(ui::heading_height(last))
                }))
        })
        .child(ui::sticky_headings(scroll.clone(), sticky))
    }

    pub(crate) fn repository(&self, name: &str) -> Option<&RepositoryDocuments> {
        self.view.chrome.repository_documents.iter().find(|r| {
            !r.documents.is_empty()
                && repository_key(&self.view.chrome.repository_documents, r) == name
        })
    }

    pub(crate) fn document_menu(&self, cx: &mut Context<Self>) -> Div {
        let groups = self.matching_documents();
        // Without a search the galleries stay in their submenu.
        let found = if self.menu_query.is_empty() {
            Vec::new()
        } else {
            self.matching_galleries()
        };
        let mut docs = column();
        if !groups.is_empty() || !found.is_empty() {
            docs = docs.child(
                ui::menu_list(&self.menu_scroll, 560.)
                    .child(self.menu_groups(groups, &found, None, cx)),
            );
        } else if !self.menu_query.is_empty() {
            return docs.child(ui::empty_menu("No documents match"));
        }
        if !self.menu_query.is_empty() {
            return docs;
        }
        let galleries = &self.view.chrome.galleries;
        if !galleries.is_empty() {
            if !self.view.chrome.documents.is_empty() {
                docs = docs.child(ui::separator());
            }
            let rows = || {
                column()
                    .flex_none()
                    .children(galleries.iter().map(|g| self.gallery_item(g, cx)))
            };
            let (title, count) = (GALLERIES.into(), galleries.len());
            docs = docs.child(self.submenu_row(
                SubmenuKind::Galleries,
                title,
                Icon::Gallery,
                count,
                rows,
                cx,
            ));
        }
        let repos = self
            .view
            .chrome
            .repository_documents
            .iter()
            .filter(|r| !r.documents.is_empty());
        for (i, repo) in repos.enumerate() {
            if i == 0 && !self.view.chrome.documents.is_empty() && galleries.is_empty() {
                docs = docs.child(ui::separator());
            }
            let key = repository_key(&self.view.chrome.repository_documents, repo);
            let kind = SubmenuKind::Repository(key.into());
            let title = format!("In {key}");
            let body = || self.menu_groups(document_groups(&repo.documents), &[], Some(key), cx);
            let count = repo.documents.len();
            docs = docs.child(self.submenu_row(kind, title, Icon::Folder, count, body, cx));
        }
        docs
    }

    /// A row that opens a submenu, and the submenu beside it while it is open.
    fn submenu_row(
        &self,
        kind: SubmenuKind,
        title: String,
        mark: Icon,
        count: usize,
        body: impl FnOnce() -> Div,
        cx: &Context<Self>,
    ) -> ui::Action {
        let mut item = Control::menu_row(kind.id(), title.clone()).content(|el| {
            el.child(glyph(mark))
                .child(ui::menu_label(title))
                .child(ui::menu_meta(count.to_string()))
                .child(icon(Icon::Right, DIM).size(units(13.)))
        });
        let child = self.popup.as_ref().and_then(Popup::child);
        if let Some(child) = child.filter(|child| child.kind == kind) {
            item = item.submenu(300., body(), &child.scroll);
        }
        self.bind_in(Layer::Menu, item, Intent::Submenu(kind), cx)
    }
}

#[test]
fn compact_document_ages_keep_whole_days_and_omit_invalid_dates() {
    use std::time::{Duration, UNIX_EPOCH};
    let now = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    for (seconds, expected) in [
        (-1, "0m"),
        (59, "0m"),
        (60, "1m"),
        (3599, "59m"),
        (3600, "1h"),
        (86399, "23h"),
        (86400, "1d"),
        (8640000, "100d"),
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
        ["Research", "Specs", "Plans", "Audits", "To-dos"]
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

#[test]
fn decks_have_a_group_and_a_mark_of_their_own_before_notes() {
    let docs = [("NOTE", 9), ("SLIDES", 1), ("SPEC", 3), ("SLIDES", 5)].map(|(kind, seconds)| {
        SessionDocument {
            kind: kind.into(),
            at: Some(prost_types::Timestamp { seconds, nanos: 0 }),
            ..Default::default()
        }
    });
    let groups: Vec<_> = document_groups(&docs)
        .into_iter()
        .map(|(heading, rows)| {
            (
                heading,
                rows.iter().map(|d| d.at.unwrap().seconds).collect(),
            )
        })
        .collect();
    let expected = [
        ("Specs", vec![3]),
        ("Slides", vec![5, 1]),
        ("Notes", vec![9]),
    ];
    assert_eq!(groups, expected.map(|(name, rows)| (name.to_owned(), rows)));
    assert!(matches!(TabIcon::document("SLIDES", ""), TabIcon::Slides));
    assert!(matches!(TabIcon::document("NOTE", ""), TabIcon::Note));
}
