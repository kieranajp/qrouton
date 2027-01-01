use super::{Action, Commands, View, bounded};
use crate::terminal::Target;
use qrouton_rpc::{
    Connection,
    v1::{self, picker_service_client::PickerServiceClient},
};
use tokio::{sync::oneshot, task::JoinHandle};
use tonic::Status;

/// A confirmed request to switch `slug` to guided. Dropping it unanswered says that nobody knows
/// whether the agent got the line.
pub struct Ask {
    pub(super) slug: String,
    input: v1::PickerInput,
    reply: oneshot::Sender<Result<(), Status>>,
}

impl Commands {
    pub fn ask_for_summary(
        &self,
        view: &View,
        slug: String,
        input: v1::PickerInput,
    ) -> oneshot::Receiver<Result<(), Status>> {
        let (reply, receiver) = oneshot::channel();
        self.send(view, Action::Guide(Ask { slug, input, reply }));
        receiver
    }
}

impl Ask {
    pub(super) fn answer(self, result: Result<(), Status>) {
        let _ = self.reply.send(result);
    }

    /// Answers before anything was sent.
    pub(super) fn refuse(self, why: impl Into<String>) {
        self.answer(Err(Status::failed_precondition(why)));
    }

    pub(super) fn dispatch(
        self,
        conn: &Connection,
        target: Target,
    ) -> JoinHandle<Result<(), Status>> {
        let mut api = PickerServiceClient::new(conn.channel.clone());
        let request = conn.identity.request(v1::PickerServiceConfirmRequest {
            slug: self.slug.clone(),
            input: Some(self.input.clone()),
            guided: true,
            terminal_id: target.id,
            lifetime: target.lifetime,
            generation: target.generation,
            ..Default::default()
        });
        tokio::spawn(async move {
            let result = bounded(api.confirm(request)).await;
            self.answer(result.map(|_| ()));
            // The dialog says what went wrong, so the terminal need not.
            Ok(())
        })
    }
}
