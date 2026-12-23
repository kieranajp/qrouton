use qrouton_probe::{
    v1::{
        self, event::Payload, session_service_client::SessionServiceClient,
        terminal_service_client::TerminalServiceClient, window_service_client::WindowServiceClient,
    },
    Caller, Connection, Identity,
};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};
use tonic::{transport::Channel, Request, Status};

#[derive(Default)]
struct Terminal {
    id: String,
    lifetime: String,
    generation: u64,
    revision: u64,
    next: Option<u64>,
}

impl Terminal {
    fn accepts(&self, id: &str, lifetime: &str) -> bool {
        self.id == id && self.lifetime == lifetime
    }

    fn output(&mut self, out: &v1::TerminalOutput) -> Result<Value, Status> {
        if let Some(next) = self.next {
            if !out.reset && out.offset != next {
                return Err(Status::data_loss(
                    "terminal byte offset changed without a reset",
                ));
            }
        }
        self.next = Some(out.offset + out.data.len() as u64);
        Ok(json!({
            "data": String::from_utf8_lossy(&out.data), "offset": out.offset,
            "next": self.next, "replay": out.replay, "reset": out.reset,
            "exit": out.exit_code
        }))
    }
}

pub struct Client {
    socket: PathBuf,
    protocol: u32,
    identity: Option<Identity>,
    connection: Option<Connection>,
    session: String,
    seq: u64,
    terminal: Terminal,
}

impl Client {
    pub fn new(socket: PathBuf, protocol: u32) -> Self {
        Self {
            socket,
            protocol,
            identity: None,
            connection: None,
            session: String::new(),
            seq: 0,
            terminal: Terminal::default(),
        }
    }

    fn request<T>(&self, body: T) -> Request<T> {
        self.identity.as_ref().expect("connected").request(body)
    }

    fn connection(&self) -> Result<&Connection, Status> {
        self.connection
            .as_ref()
            .ok_or_else(|| Status::unavailable("disconnected"))
    }

    fn channel(&self) -> Result<Channel, Status> {
        Ok(self.connection()?.channel.clone())
    }

    pub async fn connect(&mut self) -> Result<(), Status> {
        self.connection = None;
        let caller = Caller {
            name: env!("CARGO_PKG_NAME"),
            build: env!("CARGO_PKG_VERSION"),
            protocol: self.protocol,
        };
        let conn = caller
            .connect(
                &self.socket,
                self.identity.as_ref(),
                self.seq,
                &self.session,
            )
            .await?;
        if self
            .identity
            .as_ref()
            .is_some_and(|id| id.instance != conn.identity.instance)
        {
            self.seq = 0;
            self.terminal = Terminal::default();
            self.session.clear();
        }
        self.identity = Some(conn.identity.clone());
        self.connection = Some(conn);
        self.snapshot(None).await?;
        if !self.terminal.id.is_empty() {
            self.attach(self.terminal.id.clone()).await?;
        }
        Ok(())
    }

    async fn snapshot(&mut self, session: Option<String>) -> Result<Value, Status> {
        let snapshot = self
            .connection
            .as_mut()
            .ok_or_else(|| Status::unavailable("disconnected"))?
            .snapshot(session)
            .await?;
        let chrome = snapshot.chrome.unwrap_or_default();
        self.session = chrome.slug;
        self.seq = snapshot.seq;
        Ok(json!({"session": self.session, "seq": self.seq, "terminal": chrome.terminal}))
    }

    async fn attach(&mut self, id: String) -> Result<Value, Status> {
        let mut terminal = TerminalServiceClient::new(self.channel()?);
        let old = &self.terminal;
        if !old.id.is_empty() && old.id != id {
            return Err(Status::failed_precondition(
                "detach the current terminal first",
            ));
        }
        let reply = terminal
            .attach(self.request(v1::AttachRequest {
                terminal_id: id.clone(),
                lifetime: old.lifetime.clone(),
                from_offset: old.next,
                acks: false,
            }))
            .await?
            .into_inner();
        if reply.lifetime != old.lifetime {
            self.terminal.next = None;
        }
        self.terminal.id = id;
        self.terminal.lifetime = reply.lifetime;
        self.terminal.generation = reply.generation;
        self.terminal.revision = reply.revision;
        Ok(json!({"lifetime": self.terminal.lifetime, "generation": reply.generation}))
    }

    async fn read(&mut self) -> Result<Value, Status> {
        let mut resynced = false;
        loop {
            let stream = &mut self
                .connection
                .as_mut()
                .ok_or_else(|| Status::unavailable("disconnected"))?
                .stream;
            let response = stream
                .message()
                .await?
                .ok_or_else(|| Status::unavailable("event stream ended"))?;
            let Some(event) = response.event else {
                continue;
            };
            let t = &mut self.terminal;
            let newer = event.seq > self.seq;
            self.seq = self.seq.max(event.seq);
            match event.payload {
                Some(Payload::TerminalOutput(out))
                    if t.accepts(&out.terminal_id, &out.lifetime) =>
                {
                    let mut reply = t.output(&out)?;
                    reply["resynced"] = json!(resynced);
                    return Ok(reply);
                }
                Some(Payload::TerminalExit(exit))
                    if t.accepts(&exit.terminal_id, &exit.lifetime) =>
                {
                    return Ok(json!({"exit":exit.code}));
                }
                Some(Payload::TerminalControl(control))
                    if t.accepts(&control.terminal_id, &control.lifetime)
                        && control.revision > t.revision =>
                {
                    t.generation = control.generation;
                    t.revision = control.revision;
                }
                Some(Payload::Resync(_)) => {
                    self.snapshot(None).await?;
                    resynced = true;
                }
                Some(Payload::Chrome(fields)) if newer => self.session = fields.slug,
                Some(Payload::CapabilityRequest(request)) => {
                    return Err(Status::internal(format!(
                        "asked to act without offering to: {request:?}"
                    )))
                }
                _ => {}
            }
        }
    }

    pub async fn run(&mut self, line: &str) -> Result<Value, Status> {
        let (op, rest) = line.split_once(' ').unwrap_or((line, ""));
        match op {
            "disconnect" => {
                self.connection = None;
                return Ok(json!({"ok":true}));
            }
            "hello" | "reconnect" => {
                if op == "reconnect" {
                    self.connect().await?;
                }
                let id = self.identity.as_ref().expect("successful handshake");
                return Ok(json!({"instance":id.instance,"client":id.id()}));
            }
            "show" => {
                SessionServiceClient::new(self.channel()?)
                    .show(self.request(v1::SessionServiceShowRequest { slug: rest.into() }))
                    .await?;
                return self.snapshot(None).await;
            }
            "watch" => return self.snapshot(Some(rest.into())).await,
            "list" => {
                let reply = WindowServiceClient::new(self.channel()?)
                    .list_terminals(self.request(v1::ListTerminalsRequest {
                        session: self.session.clone(),
                    }))
                    .await?
                    .into_inner();
                let terminals: Vec<_> = reply
                    .terminals
                    .into_iter()
                    .map(|t| {
                        let size = t.size.unwrap_or_default();
                        json!({
                            "id": t.terminal_id, "kind": t.kind, "lifetime": t.lifetime,
                            "cols": size.cols, "rows": size.rows
                        })
                    })
                    .collect();
                return Ok(json!({"terminals":terminals}));
            }
            "attach" => return self.attach(rest.into()).await,
            "read" => {
                return tokio::time::timeout(Duration::from_secs(10), self.read())
                    .await
                    .map_err(|_| Status::deadline_exceeded("read timed out"))?
            }
            _ => {}
        }

        let mut terminal = TerminalServiceClient::new(self.channel()?);
        let terminal_id = self.terminal.id.clone();
        let lifetime = self.terminal.lifetime.clone();
        let generation = self.terminal.generation;
        match op {
            "acquire" | "resize" => {
                let (size, takeover) = dimensions(rest)?;
                if op == "acquire" {
                    let reply = terminal
                        .acquire_control(self.request(v1::AcquireControlRequest {
                            terminal_id,
                            lifetime,
                            size: Some(size),
                            takeover,
                        }))
                        .await?
                        .into_inner();
                    self.terminal.generation = reply.generation;
                    self.terminal.revision = reply.revision;
                    return Ok(json!({"generation":reply.generation}));
                }
                terminal
                    .resize(self.request(v1::ResizeRequest {
                        terminal_id,
                        lifetime,
                        generation,
                        size: Some(size),
                    }))
                    .await?;
            }
            "write" => {
                let data = format!("{rest}\n").into_bytes();
                terminal
                    .write(self.request(v1::WriteRequest {
                        terminal_id,
                        lifetime,
                        generation,
                        data,
                    }))
                    .await?;
            }
            "release" => {
                terminal
                    .release_control(self.request(v1::ReleaseControlRequest {
                        terminal_id,
                        lifetime,
                        generation,
                    }))
                    .await?;
                self.terminal.generation = 0;
            }
            "detach" => {
                terminal
                    .detach(self.request(v1::DetachRequest {
                        terminal_id,
                        lifetime,
                    }))
                    .await?;
                self.terminal = Terminal::default();
            }
            _ => return Err(Status::invalid_argument("unknown command")),
        }
        Ok(json!({"ok":true}))
    }
}

fn dimensions(text: &str) -> Result<(v1::TerminalSize, bool), Status> {
    let mut words = text.split_whitespace();
    let mut dimension = || {
        words
            .next()
            .and_then(|v| v.parse::<i32>().ok())
            .filter(|v| *v > 0)
            .ok_or_else(|| Status::invalid_argument("expected positive columns and rows"))
    };
    let size = v1::TerminalSize {
        cols: dimension()?,
        rows: dimension()?,
    };
    match (words.next(), words.next()) {
        (None, None) => Ok((size, false)),
        (Some("takeover"), None) => Ok((size, true)),
        _ => Err(Status::invalid_argument("expected optional takeover")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tonic::Code;

    #[test]
    fn only_a_reset_can_move_the_cursor_past_a_gap_or_back_over_old_bytes() {
        let mut terminal = Terminal::default();
        let mut output = v1::TerminalOutput {
            data: "🐙".as_bytes().to_vec(),
            ..Default::default()
        };
        terminal.output(&output).unwrap();
        assert_eq!(terminal.next, Some(4));
        for offset in [0, 8] {
            output.offset = offset;
            assert_eq!(terminal.output(&output).unwrap_err().code(), Code::DataLoss);
            assert_eq!(terminal.next, Some(4));
        }
        output.reset = true;
        output.exit_code = Some(7);
        let last = terminal.output(&output).unwrap();
        assert_eq!(last["next"], 12);
        assert_eq!(last["exit"], 7);
    }

    #[test]
    fn terminal_events_must_match_both_id_and_lifetime() {
        let t = Terminal {
            id: "tab".into(),
            lifetime: "new".into(),
            ..Default::default()
        };
        assert!(t.accepts("tab", "new"));
        assert!(!t.accepts("tab", "old"));
        assert!(!t.accepts("other", "new"));
    }
}
