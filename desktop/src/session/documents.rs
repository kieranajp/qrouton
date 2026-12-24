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
        let tabs = &view.surfaces.tabs;
        let open = |id: &str| tabs.iter().any(|t| t.kind == "document" && t.id == id);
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
        view.documents.insert(id, Arc::new(document));
    }

    pub async fn receive(&mut self, view: &mut View) -> bool {
        if self.reads.is_empty() {
            return std::future::pending().await;
        }
        let Some(Ok((task, (id, result)))) = self.reads.join_next_with_id().await else {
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
