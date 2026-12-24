use super::{Action, Commands, View, bounded};
use crate::{
    artifacts::{Artifact, Kind},
    terminal::Target,
};
use qrouton_rpc::{
    Connection, MAX_MESSAGE,
    v1::{self, window_service_client::WindowServiceClient},
};
use tokio::{sync::oneshot, task::JoinSet};
use tonic::Status;

pub enum Review {
    Save(String),
    Send(Target),
}
pub type Receipt = Result<Option<String>, Status>;

pub struct Request {
    id: String,
    hash: String,
    action: Review,
    reply: oneshot::Sender<Receipt>,
}
impl Commands {
    pub fn review(&self, view: &View, id: &str, action: Review) -> oneshot::Receiver<Receipt> {
        let (reply, receiver) = oneshot::channel();
        if let Some(doc) = view.documents.get(id) {
            self.send(
                view,
                Action::Review(Request {
                    id: id.into(),
                    hash: doc.hash.clone(),
                    action,
                    reply,
                }),
            );
        }
        receiver
    }
}

pub(super) struct Completed {
    pub id: String,
    pub base: String,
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
    pub(super) fn start(self, conn: &Connection, view: &View, tasks: &mut JoinSet<Completed>) {
        let Some(doc) = view.documents.get(&self.id).filter(|d| {
            d.hash == self.hash
                && !d.hash.is_empty()
                && !d.source.is_empty()
                && view.selected_tab() == Some(self.id.as_str())
        }) else {
            return;
        };
        if let Review::Send(target) = &self.action
            && view.conversation() != Some(target)
        {
            return;
        }
        let doc = doc.clone();
        let identity = conn.identity.clone();
        let mut api =
            WindowServiceClient::new(conn.channel.clone()).max_decoding_message_size(MAX_MESSAGE);
        tasks.spawn(async move {
            let window_id = self.id.clone();
            let mut fresh = None;
            let result = match self.action {
                Review::Save(text) => {
                    let req = identity.request(v1::WindowServiceSaveAnswersRequest {
                        window_id: window_id.clone(),
                        hash: self.hash.clone(),
                        text: text.clone(),
                    });
                    match bounded(api.save_answers(req)).await {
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
                            fresh = bounded(api.content(
                                identity.request(v1::WindowServiceContentRequest { window_id }),
                            ))
                            .await
                            .ok()
                            .and_then(|r| r.into_inner().document);
                            Err(error)
                        }
                    }
                }
                Review::Send(Target {
                    id: terminal_id,
                    lifetime,
                    generation,
                }) => {
                    let artifact = Artifact::parse(&doc);
                    match artifact.kind.filter(|_| artifact.can_send()) {
                        Some(Kind::Spec) => bounded(api.send_spec_answers(identity.request(
                            v1::WindowServiceSendSpecAnswersRequest {
                                window_id,
                                terminal_id,
                                lifetime,
                                generation,
                            },
                        )))
                        .await
                        .map(|_| None),
                        Some(Kind::Audit) => bounded(api.send_audit_triage(identity.request(
                            v1::WindowServiceSendAuditTriageRequest {
                                window_id,
                                terminal_id,
                                lifetime,
                                generation,
                            },
                        )))
                        .await
                        .map(|_| None),
                        Some(Kind::Todo) => bounded(api.send_todo_update(identity.request(
                            v1::WindowServiceSendTodoUpdateRequest {
                                window_id,
                                terminal_id,
                                lifetime,
                                generation,
                            },
                        )))
                        .await
                        .map(|_| None),
                        _ => Err(Status::failed_precondition("No saved decisions to send.")),
                    }
                }
            };
            Completed {
                id: self.id,
                base: self.hash,
                fresh,
                result,
                reply: self.reply,
            }
        });
    }
}
