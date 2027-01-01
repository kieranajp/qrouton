use super::*;
use v1::update_service_client::UpdateServiceClient;

/// How often the notice asks again what is running.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(1);

/// What a restart would have to wait for.
#[derive(Default, PartialEq)]
pub(super) enum Running {
    #[default]
    Asking,
    /// An older daemon can't say, and refuses if it must.
    Unknown,
    Counted {
        agents: i32,
        shells: i32,
        commands: i32,
    },
}

impl Running {
    fn count(sessions: &[v1::RunningSession]) -> Self {
        let sum = |of: fn(&v1::RunningSession) -> i32| sessions.iter().map(of).sum();
        Self::Counted {
            agents: sum(|s| s.agents),
            shells: sum(|s| s.shells),
            commands: sum(|s| s.commands.len() as i32),
        }
    }
}

impl Settings {
    fn notice_shows(&self) -> bool {
        self.restart && self.page == Page::Folders && self.form.is_some() && self.rpc.active()
    }

    /// Follows what is running for as long as the notice shows.
    pub(super) fn watch_running(&mut self, cx: &mut Context<Self>) {
        if self.watching || !self.notice_shows() {
            return;
        }
        self.watching = true;
        self.running = Running::Asking;
        cx.spawn(async move |this, cx| {
            while let Ok(true) = this.update(cx, |this, cx| this.ask_running(cx)) {
                cx.background_executor().timer(REFRESH).await;
            }
        })
        .detach();
    }

    /// Returns whether to go on asking.
    fn ask_running(&mut self, cx: &mut Context<Self>) -> bool {
        self.watching = self.notice_shows();
        if self.watching {
            self.rpc.dispatch(
                cx,
                |rpc| async move {
                    UpdateServiceClient::new(rpc.channel)
                        .running(rpc.identity.request(v1::UpdateServiceRunningRequest {}))
                        .await
                },
                |this, reply, _| {
                    this.running = match reply {
                        Ok(reply) => Running::count(&reply.into_inner().sessions),
                        Err(_) => Running::Unknown,
                    };
                },
            );
        }
        self.watching
    }

    pub(super) fn restart(&mut self, cx: &mut Context<Self>) {
        if !self.rpc.active() || self.draft_open(cx) {
            return;
        }
        self.commit_all(cx);
        if self.saving() {
            self.after = Some(After::Restart);
            return;
        }
        request(
            cx,
            &self.rpc,
            |rpc| async move {
                SettingsServiceClient::new(rpc.channel)
                    .relaunch(rpc.identity.request(v1::SettingsServiceRelaunchRequest {}))
                    .await?;
                Ok(())
            },
            |this, r, _| this.message = r.err().unwrap_or_else(|| "Reconnecting…".into()),
        );
    }

    pub(super) fn restart_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.restart || !self.rpc.active() {
            return None;
        }
        let blocked = match self.running {
            Running::Counted {
                agents,
                shells,
                commands,
            } => running_now(agents, shells, commands),
            Running::Asking | Running::Unknown => Some(strings::RESTART_HINT.into()),
        };
        let ready = blocked.is_none() || self.running == Running::Unknown;
        let detail = if self.drafting {
            Some(strings::RESTART_ENDS_DRAFT.into())
        } else {
            blocked
        };
        let key = Control::button("restart", RESTART, Button::Neutral);
        let key = if self.drafting || !ready {
            key.disabled()
        } else {
            key.on_activate(cx.listener(|this, _, _, cx| this.restart(cx)))
                .reveal(self.scroll())
        };
        Some(
            row()
                .debug_selector(|| "restart-notice".into())
                .flex_none()
                .mx(units(-14.))
                .mt(units(6.))
                .px(units(14.))
                .py(units(12.))
                .gap(units(14.))
                .rounded(units(RADIUS))
                .bg(rgb(RAISED))
                .child(icon(Icon::Restart, GOLD))
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .child(strings::RESTART_FOLDERS)
                        .children(detail.map(|detail| small().child(detail))),
                )
                .child(key),
        )
    }
}
