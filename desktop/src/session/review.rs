use super::{Action, Commands, View, bounded, terminals::TerminalRpc};
use crate::{
    artifacts::{Artifact, Kind},
    terminal::Target,
};
use qrouton_rpc::{
    Connection, MAX_MESSAGE,
    v1::{self, window_service_client::WindowServiceClient},
};
use tokio::{
    sync::oneshot,
    task::{JoinHandle, JoinSet},
};
use tonic::Status;

pub enum Review {
    Save(String),
    Send(Target),
}
pub type Receipt = Result<Option<String>, Status>;

pub struct Request {
    id: String,
    hash: String,
    source: String,
    reply: oneshot::Sender<Receipt>,
}
impl Commands {
    pub fn review(&self, view: &View, id: &str, action: Review) -> oneshot::Receiver<Receipt> {
        let (reply, receiver) = oneshot::channel();
        if let Some(doc) = view.documents.get(id) {
            self.send(
                view,
                Action::Review(
                    Request {
                        id: id.into(),
                        hash: doc.hash.clone(),
                        source: doc.source.clone(),
                        reply,
                    },
                    action,
                ),
            );
        }
        receiver
    }
}

pub(super) struct Completed {
    pub id: String,
    pub submitted: Option<std::sync::Arc<v1::Document>>,
    pub fresh: Option<v1::Document>,
    result: Receipt,
    reply: oneshot::Sender<Receipt>,
}

impl Completed {
    pub fn finish(self) {
        let _ = self.reply.send(self.result);
    }
}

impl Request {
    fn document<'a>(&self, view: &'a View) -> Option<&'a std::sync::Arc<v1::Document>> {
        view.documents.get(&self.id).filter(|d| {
            d.hash == self.hash
                && !d.hash.is_empty()
                && d.source == self.source
                && !d.source.is_empty()
                && view.selected_tab() == Some(self.id.as_str())
        })
    }

    pub(super) fn save(
        self,
        conn: &Connection,
        view: &View,
        text: String,
        tasks: &mut JoinSet<Completed>,
    ) {
        let Some(doc) = self.document(view).cloned() else {
            return;
        };
        let identity = conn.identity.clone();
        let mut api =
            WindowServiceClient::new(conn.channel.clone()).max_decoding_message_size(MAX_MESSAGE);
        tasks.spawn(async move {
            let window_id = self.id.clone();
            let fresh;
            let req = identity.request(v1::WindowServiceSaveAnswersRequest {
                window_id: window_id.clone(),
                hash: self.hash.clone(),
                text: text.clone(),
            });
            let result = match bounded(api.save_answers(req)).await {
                Ok(saved) => {
                    let hash = saved.into_inner().hash;
                    fresh = Some(v1::Document {
                        text,
                        hash: hash.clone(),
                        ..doc.as_ref().clone()
                    });
                    Ok(Some(hash))
                }
                Err(error) => {
                    fresh =
                        bounded(api.content(
                            identity.request(v1::WindowServiceContentRequest { window_id }),
                        ))
                        .await
                        .ok()
                        .and_then(|r| r.into_inner().document);
                    Err(error)
                }
            };
            Completed {
                id: self.id,
                submitted: result.is_ok().then_some(doc),
                fresh,
                result,
                reply: self.reply,
            }
        });
    }

    pub(super) fn eligible(&self, view: &View) -> bool {
        !self.reply.is_closed()
            && self
                .document(view)
                .is_some_and(|doc| Artifact::parse(doc).can_send())
    }

    pub(super) fn dispatch(
        self,
        conn: &impl TerminalRpc,
        view: &View,
        target: Target,
    ) -> Option<JoinHandle<Result<(), Status>>> {
        if target.generation == 0 || view.conversation() != Some(&target) || self.reply.is_closed()
        {
            return None;
        }
        let artifact = Artifact::parse(self.document(view)?);
        let Some(kind) = artifact.kind.filter(|_| artifact.can_send()) else {
            let _ = self.reply.send(Err(Status::failed_precondition(
                "No saved decisions to send.",
            )));
            return None;
        };
        let rpc = conn.send(self.id, target, kind);
        Some(tokio::spawn(async move {
            let result = bounded(rpc).await;
            let _ = self.reply.send(result.clone().map(|_| None));
            result
        }))
    }
}

pub(super) fn send(
    conn: &Connection,
    window_id: String,
    target: Target,
    kind: Kind,
) -> impl Future<Output = Result<(), Status>> + Send + 'static {
    let identity = conn.identity.clone();
    let mut api = WindowServiceClient::new(conn.channel.clone());
    async move {
        let Target {
            id: terminal_id,
            lifetime,
            generation,
            ..
        } = target;
        match kind {
            Kind::Spec => api
                .send_spec_answers(identity.request(v1::WindowServiceSendSpecAnswersRequest {
                    window_id,
                    terminal_id,
                    lifetime,
                    generation,
                }))
                .await
                .map(|_| ()),
            Kind::Audit => api
                .send_audit_triage(identity.request(v1::WindowServiceSendAuditTriageRequest {
                    window_id,
                    terminal_id,
                    lifetime,
                    generation,
                }))
                .await
                .map(|_| ()),
            Kind::Todo => api
                .send_todo_update(identity.request(v1::WindowServiceSendTodoUpdateRequest {
                    window_id,
                    terminal_id,
                    lifetime,
                    generation,
                }))
                .await
                .map(|_| ()),
            _ => unreachable!(),
        }
    }
}
