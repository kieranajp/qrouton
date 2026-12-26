use super::{Session, View};
use qrouton_rpc::{
    Connection,
    v1::{self, settings_service_client::SettingsServiceClient},
};
use tonic::Status;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zoom {
    In,
    Out,
    Reset,
}

impl View {
    pub fn scale(&self) -> f32 {
        self.ui_scale.unwrap_or(100) as f32 / 100.
    }
}

impl Session {
    pub(super) async fn load_scale(&mut self, conn: &mut Connection) -> Result<(), Status> {
        if self.identity.as_ref().is_some_and(|id| {
            id.id() == conn.identity.id() && id.instance == conn.identity.instance
        }) {
            // Private scale events are not replayed after a disconnect.
            if let Some(percent) = self.last_adjustment.take() {
                self.view.ui_scale = Some(percent);
            }
            return Ok(());
        }
        self.last_adjustment = None;
        let reply = SettingsServiceClient::new(conn.channel.clone())
            .load(conn.identity.request(v1::SettingsServiceLoadRequest {}))
            .await?;
        self.view.ui_scale = reply
            .into_inner()
            .view
            .map(|view| view.ui_scale)
            .filter(|n| *n > 0);
        Ok(())
    }

    pub async fn adjust_scale(&mut self, conn: &mut Connection, zoom: Zoom) -> Result<(), Status> {
        let action = match zoom {
            Zoom::In => "in",
            Zoom::Out => "out",
            Zoom::Reset => "reset",
        };
        let request = conn
            .identity
            .request(v1::SettingsServiceAdjustUiScaleRequest {
                action: action.into(),
            });
        let result = SettingsServiceClient::new(conn.channel.clone())
            .adjust_ui_scale(request)
            .await;
        if let Some(reply) = self.view.command_result(result)? {
            self.last_adjustment = Some(reply.into_inner().scale);
        }
        Ok(())
    }
}
