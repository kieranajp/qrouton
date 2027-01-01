use super::{View, bounded};
use crate::{gallery::media::token, strings};
use qrouton_rpc::{
    Connection, MAX_MESSAGE,
    v1::{self, window_service_client::WindowServiceClient},
};
use std::{collections::HashMap, sync::Arc};
use tokio::task::{AbortHandle, JoinSet};
use tonic::{Code, Response, Status};

async fn request(
    conn: &mut Connection,
    view: &View,
    name: String,
    line: Option<i32>,
) -> Result<Response<v1::WindowServiceOpenDocumentResponse>, Status> {
    let request = v1::WindowServiceOpenDocumentRequest {
        session: view.chrome.slug.clone(),
        name,
        line,
    };
    WindowServiceClient::new(conn.channel.clone())
        .open_document(conn.identity.request(request))
        .await
}

/// Splits `path:12` or `path:12-20` into the path and its first line.
fn place(location: &str) -> (&str, Option<i32>) {
    let line = |lines: &str| {
        let (first, last) = lines.split_once('-').unwrap_or((lines, "1"));
        let line: i32 = first.parse().ok()?;
        (line > 0 && last.parse::<u32>().is_ok()).then_some(line)
    };
    location
        .rsplit_once(':')
        .and_then(|(path, lines)| Some((path, Some(line(lines)?))))
        .unwrap_or((location, None))
}

// Catches a range or a colon in a name that opens the wrong file or line.
#[test]
fn a_location_ends_in_a_line_only_when_it_reads_as_one() {
    for (location, expected) in [
        ("lib/rows.py:88", ("lib/rows.py", Some(88))),
        ("main.go:41-50", ("main.go", Some(41))),
        ("main.go", ("main.go", None)),
        ("main.go:0", ("main.go:0", None)),
        ("main.go:-4", ("main.go:-4", None)),
        ("a:b.go", ("a:b.go", None)),
        ("a:b.go:7", ("a:b.go", Some(7))),
        ("main.go:99999999999", ("main.go:99999999999", None)),
    ] {
        assert_eq!(place(location), expected, "{location}");
    }
}

#[derive(Default)]
pub(super) struct Documents {
    pub(super) reviews: JoinSet<super::review::Completed>,
    drawings: JoinSet<(String, u32, Result<Vec<v1::RenderedDiagram>, Status>)>,
    reports: JoinSet<()>,
    showing: Option<(String, u32)>,
    sequence: u64,
    reads: JoinSet<(String, Result<v1::Document, Status>)>,
    pending: HashMap<String, AbortHandle>,
}

impl Documents {
    pub async fn open(
        &self,
        conn: &mut Connection,
        view: &mut View,
        name: String,
        line: Option<i32>,
    ) -> Result<(), Status> {
        if view.has_document(&name) {
            let result = request(conn, view, name, line).await;
            view.command_result(result)?;
        }
        Ok(())
    }

    pub async fn open_gallery(
        &self,
        conn: &mut Connection,
        view: &mut View,
        folder: String,
    ) -> Result<(), Status> {
        if view.chrome.galleries.iter().any(|g| g.folder == folder) {
            let request = v1::WindowServiceOpenGalleryRequest {
                session: view.chrome.slug.clone(),
                folder,
            };
            let result = WindowServiceClient::new(conn.channel.clone())
                .open_gallery(conn.identity.request(request))
                .await;
            view.command_result(result)?;
        }
        Ok(())
    }

    /// Opens a path that a document names. The daemon decides whether it is in the session.
    pub async fn locate(
        &self,
        conn: &mut Connection,
        view: &mut View,
        location: &str,
    ) -> Result<(), Status> {
        let (name, line) = place(location);
        match request(conn, view, name.into(), line).await {
            // An older daemon refuses a path with the code of a lost connection.
            Err(refusal) if refusal.code() == Code::Unknown => {
                view.notice = Some(refusal.message().to_owned());
            }
            result => {
                view.command_result(result)?;
            }
        }
        Ok(())
    }

    pub fn sync(&mut self, conn: &Connection, view: &mut View) {
        if self
            .showing
            .as_ref()
            .is_some_and(|(id, _)| view.selected_tab() != Some(id))
        {
            self.hide(conn);
        }
        let tabs = &view.surfaces.tabs;
        let open = |id: &str| tabs.iter().any(|t| t.kind == "document" && t.id == id);
        view.diagrams.retain(|id, _| open(id));
        view.documents.retain(|id, _| open(id));
        view.completed_saves.retain(|id, _| open(id));
        view.document_errors.retain(|id, _| open(id));
        self.pending.retain(|id, handle| {
            if open(id) {
                return true;
            }
            handle.abort();
            false
        });
        for tab in tabs.iter().filter(|t| t.kind == "document") {
            let id = &tab.id;
            if view.documents.contains_key(id)
                || view.document_errors.contains_key(id)
                || self.pending.contains_key(id)
            {
                continue;
            }
            let mut api = WindowServiceClient::new(conn.channel.clone())
                .max_decoding_message_size(MAX_MESSAGE);
            let request = conn.identity.request(v1::WindowServiceContentRequest {
                window_id: id.clone(),
            });
            let window = id.clone();
            let handle = self.reads.spawn(async move {
                let result = bounded(api.content(request)).await.and_then(|reply| {
                    reply
                        .into_inner()
                        .document
                        .ok_or_else(|| Status::data_loss(strings::NO_DOCUMENT))
                });
                (window, result)
            });
            self.pending.insert(id.clone(), handle);
        }
    }

    pub fn update(&mut self, view: &mut View, id: String, document: v1::Document) {
        let current = view.documents.get(&id);
        if document.format == "assets" {
            let Some(key) = token(&document) else {
                if current.is_none() {
                    view.document_errors.insert(id, "Invalid gallery.".into());
                }
                return;
            };
            if current.is_some_and(|old| {
                token(old) != Some(key)
                    || old.revision >= document.revision
                    || old.assets != document.assets
            }) {
                return;
            }
        } else if current.is_some_and(|old| {
            old.format == "assets"
                || old.source == document.source && old.viewport_epoch > document.viewport_epoch
        }) {
            return;
        }
        view.document_errors.remove(&id);
        if view
            .documents
            .get(&id)
            .is_none_or(|old| old.hash != document.hash)
        {
            view.diagrams.remove(&id);
        }
        view.documents.insert(id, Arc::new(document));
    }

    pub async fn focus_asset(
        &mut self,
        conn: &mut Connection,
        view: &mut View,
        id: String,
        index: i32,
        key: String,
        request: u64,
    ) {
        let Some(current) = view.documents.get(&id).filter(|doc| {
            view.selected_tab() == Some(id.as_str())
                && token(doc) == Some(&key)
                && (1..=doc.assets.len() as i32).contains(&index)
        }) else {
            view.gallery_reply = Some((request, false));
            return;
        };
        let mut api = WindowServiceClient::new(conn.channel.clone());
        let mut req = conn.identity.request(v1::WindowServiceFocusAssetRequest {
            session: view.chrome.slug.clone(),
            window_id: id.clone(),
            index,
        });
        req.set_timeout(std::time::Duration::from_secs(3));
        let reply = api
            .focus_asset(req)
            .await
            .ok()
            .and_then(|r| r.into_inner().selection)
            .filter(|s| {
                s.current_index == index
                    && s.count == current.assets.len() as i32
                    && s.revision > current.revision
            });
        view.gallery_reply = Some((request, reply.is_some()));
        if let Some(selected) = reply {
            let mut next = current.as_ref().clone();
            next.current_index = selected.current_index;
            next.revision = selected.revision;
            self.update(view, id, next);
        }
    }

    fn reconcile(
        &mut self,
        view: &mut View,
        id: &str,
        submitted: Option<&Arc<v1::Document>>,
        fresh: v1::Document,
    ) {
        let Some(current) = view.documents.get(id) else {
            return;
        };
        // Loading Content advances the epoch. A push at that same epoch is newer.
        let current_request = match submitted {
            Some(original) => Arc::ptr_eq(current, original),
            None => fresh.viewport_epoch > current.viewport_epoch,
        };
        if current.source == fresh.source && current_request {
            self.update(view, id.into(), fresh);
        }
    }

    pub fn report(
        &mut self,
        conn: &Connection,
        view: &View,
        id: String,
        report: v1::ViewportReport,
    ) {
        if view.selected_tab() != Some(&id)
            || view
                .documents
                .get(&id)
                .is_none_or(|doc| doc.format == "assets" || doc.viewport_epoch != report.epoch)
        {
            return;
        }
        self.showing = Some((id.clone(), report.epoch));
        let send = self.measurement(conn, id, report);
        self.reports.spawn(send);
    }

    pub fn hide(&mut self, conn: &Connection) -> Option<tokio::task::JoinHandle<()>> {
        let (id, epoch) = self.showing.take()?;
        let report = v1::ViewportReport {
            epoch,
            ..Default::default()
        };
        Some(tokio::spawn(self.measurement(conn, id, report)))
    }

    fn measurement(
        &mut self,
        conn: &Connection,
        id: String,
        mut report: v1::ViewportReport,
    ) -> impl Future<Output = ()> + use<> {
        self.sequence += 1;
        report.seq = self.sequence;
        let mut api = WindowServiceClient::new(conn.channel.clone());
        let request = conn
            .identity
            .request(v1::WindowServiceReportViewportRequest {
                window_id: id,
                report: Some(report),
            });
        async move {
            let _ = bounded(api.report_viewport(request)).await;
        }
    }

    pub fn draw(&mut self, conn: &Connection, view: &mut View, id: String, hash: String) {
        if view.documents.get(&id).is_none_or(|doc| doc.hash != hash)
            || view.diagrams.contains_key(&id)
        {
            return;
        }
        use std::hash::BuildHasher;
        let request = std::hash::RandomState::new().hash_one(&id) as u32;
        view.diagrams.insert(
            id.clone(),
            crate::diagrams::Diagrams {
                request,
                ..Default::default()
            },
        );
        let mut api =
            WindowServiceClient::new(conn.channel.clone()).max_decoding_message_size(MAX_MESSAGE);
        let req = conn
            .identity
            .request(v1::WindowServiceRenderDiagramsRequest {
                window_id: id.clone(),
                request: request.into(),
            });
        self.drawings.spawn(async move {
            (
                id,
                request,
                bounded(api.render_diagrams(req))
                    .await
                    .map(|r| r.into_inner().diagrams),
            )
        });
    }
    pub async fn receive(&mut self, view: &mut View) -> bool {
        tokio::select! {
            Some(result) = self.reviews.join_next(), if !self.reviews.is_empty() => {
                let Ok(mut done) = result else { return false };
                if let Some(doc) = done.fresh.take() {
                    self.reconcile(view, &done.id, done.submitted.as_ref(), doc);
                }
                if view.documents.contains_key(&done.id) {
                    *view.completed_saves.entry(done.id.clone()).or_default() += 1;
                }
                done.finish();
                true
            },
            Some(result) = self.drawings.join_next(), if !self.drawings.is_empty() => {
                let Ok((id, request, result)) = result else { return false };
                let Some(draw) = view.diagrams.get_mut(&id).filter(|d| d.request == request) else {
                    return false;
                };
                match result {
                    Ok(diagrams) => for diagram in diagrams { draw.accept(diagram); },
                    Err(_) => draw.failed = true,
                }
                true
            },
            _ = self.reports.join_next(), if !self.reports.is_empty() => false,
            result = self.reads.join_next_with_id(), if !self.reads.is_empty() => self.read_done(view, result),
            else => std::future::pending().await,
        }
    }
    fn read_done(
        &mut self,
        view: &mut View,
        result: Option<
            Result<
                (tokio::task::Id, (String, Result<v1::Document, Status>)),
                tokio::task::JoinError,
            >,
        >,
    ) -> bool {
        let Some(Ok((task, (id, result)))) = result else {
            return false;
        };
        // A pushed update may have overtaken a completed read in the queue.
        if self.pending.get(&id).is_none_or(|read| read.id() != task) {
            return false;
        }
        self.pending.remove(&id);
        if let Some(current) = view.documents.get(&id)
            && !result.as_ref().is_ok_and(|doc| {
                if current.format == "assets" {
                    token(doc) == token(current) && doc.revision > current.revision
                } else {
                    doc.viewport_epoch > current.viewport_epoch
                }
            })
        {
            return false;
        }
        match result {
            Ok(document) => self.update(view, id, document),
            Err(error) => {
                view.document_errors.insert(id, error.message().to_owned());
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflict_reload_and_push_keep_the_latest_epoch_and_never_undo_a_later_edit_or_close() {
        let doc = |text: &str, viewport_epoch| v1::Document {
            text: text.into(),
            hash: text.into(),
            viewport_epoch,
            ..Default::default()
        };
        for push_first in [true, false] {
            let mut view = View::default();
            let mut docs = Documents::default();
            docs.update(&mut view, "id".into(), doc("base", 1));
            if push_first {
                docs.update(&mut view, "id".into(), doc("changed", 1));
            }
            docs.reconcile(&mut view, "id", None, doc("changed", 2));
            if !push_first {
                docs.update(&mut view, "id".into(), doc("changed", 1));
            }
            assert_eq!(view.documents["id"].as_ref(), &doc("changed", 2));
            docs.update(&mut view, "id".into(), doc("again", 3));
            docs.reconcile(&mut view, "id", None, doc("changed", 3));
            assert_eq!(view.documents["id"].as_ref(), &doc("again", 3));
            let original = view.documents["id"].clone();
            docs.update(&mut view, "id".into(), doc("saved", 3));
            docs.update(&mut view, "id".into(), doc("again", 3));
            docs.reconcile(&mut view, "id", Some(&original), doc("saved", 3));
            assert_eq!(view.documents["id"].as_ref(), &doc("again", 3));
            view.documents.clear();
            docs.reconcile(&mut view, "id", None, doc("changed", 4));
            assert!(view.documents.is_empty());
        }
    }

    #[tokio::test]
    async fn a_completed_content_read_cannot_overwrite_a_newer_push() {
        let mut view = View::default();
        let mut docs = Documents::default();
        let read = docs
            .reads
            .spawn(async { ("plan".into(), Ok(v1::Document::default())) });
        while !read.is_finished() {
            tokio::task::yield_now().await;
        }
        docs.pending.insert("plan".into(), read);
        docs.update(
            &mut view,
            "plan".into(),
            v1::Document {
                text: "latest".into(),
                ..Default::default()
            },
        );
        assert!(!docs.receive(&mut view).await);
        assert_eq!(view.documents["plan"].text, "latest");
    }
}

#[tokio::test]
async fn gallery_only_accepts_newer_revisions_of_the_same_window_from_reads_and_pushes() {
    let mut docs = Documents::default();
    let mut view = View::default();
    let make = |token: &str, index, revision| v1::Document {
        assets: (1..=3)
            .map(|i| v1::DocumentAsset {
                url: format!("/gallery/{token}/{i}"),
                source: "photo.png".into(),
                ..Default::default()
            })
            .collect(),
        current_index: index,
        revision,
        format: "assets".into(),
        ..Default::default()
    };
    docs.update(&mut view, "id".into(), make("first", 2, 3));
    docs.update(&mut view, "id".into(), make("first", 1, 2));
    docs.update(&mut view, "id".into(), make("first", 4, 4));
    docs.update(&mut view, "id".into(), make("stale", 1, 8));
    for (revision, accept) in [(1, false), (3, false), (4, true)] {
        let result = make("first", 3, revision);
        let read = docs.reads.spawn(async move { ("id".into(), Ok(result)) });
        docs.pending.insert("id".into(), read);
        assert_eq!(docs.receive(&mut view).await, accept);
        assert_eq!(
            view.documents["id"].current_index,
            if accept { 3 } else { 2 }
        );
    }
}
