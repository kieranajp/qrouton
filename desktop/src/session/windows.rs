use super::{Action, View};
use qrouton_rpc::{
    Connection,
    v1::{self, window_service_client::WindowServiceClient},
};
use tonic::Status;

pub(super) struct Selection {
    pub id: String,
    pub new_shell: bool,
}

pub(super) async fn apply(
    conn: &mut Connection,
    view: &mut View,
    action: Action,
) -> Result<Option<Selection>, Status> {
    let result = execute(conn, view, action).await;
    view.command_result(result).map(Option::flatten)
}

async fn execute(
    conn: &mut Connection,
    view: &View,
    action: Action,
) -> Result<Option<Selection>, Status> {
    let mut api = WindowServiceClient::new(conn.channel.clone());
    let session = view.chrome.slug.clone();
    let new_shell = matches!(action, Action::NewShell);
    let id = match action {
        Action::Reorder(window_id, to)
            if view.can_close(&window_id) && to > 0 && (to as usize) < view.surfaces.tabs.len() =>
        {
            api.reorder(conn.identity.request(v1::WindowServiceReorderRequest {
                session,
                window_id,
                to,
            }))
            .await?;
            return Ok(None);
        }
        Action::Close(window_id) if view.can_close(&window_id) => {
            api.close(
                conn.identity
                    .request(v1::WindowServiceCloseRequest { window_id }),
            )
            .await?;
            return Ok(None);
        }
        Action::NewShell if !session.is_empty() => {
            api.open_shell(conn.identity.request(v1::WindowServiceOpenShellRequest {
                session: session.clone(),
            }))
            .await?
            .into_inner()
            .window_id
        }
        Action::Select(id) if view.surfaces.tabs.iter().any(|t| t.id == id) => id,
        _ => return Ok(None),
    };
    api.select(conn.identity.request(v1::WindowServiceSelectRequest {
        session,
        window_id: id.clone(),
    }))
    .await?;
    let shell = new_shell
        || view
            .surfaces
            .tabs
            .iter()
            .any(|t| t.id == id && t.kind == "terminal" && t.icon == "shell");
    Ok(shell.then_some(Selection { id, new_shell }))
}
