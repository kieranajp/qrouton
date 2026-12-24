use super::{View, bounded};
use crate::strings;
use qrouton_rpc::{
    Connection, MAX_MESSAGE,
    v1::{self, window_service_client::WindowServiceClient},
};
use std::{collections::HashMap, sync::Arc};
use tokio::task::{AbortHandle, JoinSet};
use tonic::Status;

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
            let result = WindowServiceClient::new(conn.channel.clone())
                .open_document(conn.identity.request(v1::WindowServiceOpenDocumentRequest {
                    session: view.chrome.slug.clone(),
                    name,
                    line,
                }))
                .await;
            view.command_result(result)?;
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
                        .ok_or_else(|| Status::data_loss(strings::UNSUPPORTED))
                });
                (window, result)
            });
            self.pending.insert(id.clone(), handle);
        }
    }

    pub fn update(&mut self, view: &mut View, id: String, document: v1::Document) {
        if let Some(read) = self.pending.remove(&id) {
            read.abort();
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
                .is_none_or(|doc| doc.viewport_epoch != report.epoch)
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
                if view.documents.get(&done.id).is_some_and(|d| d.hash == done.base)
                    && let Some(doc) = done.fresh.take()
                {
                    self.update(view, done.id.clone(), doc);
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
        match result {
            Ok(document) => self.update(view, id, document),
            Err(error) => {
                view.document_errors
                    .insert(id, strings::connection_error(&error));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
