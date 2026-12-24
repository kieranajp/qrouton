use super::{Mode, View};
use crate::{
    strings,
    terminal::{Output, Size, Target, Terminal},
};
use qrouton_rpc::{
    Connection,
    v1::{
        self, event::Payload, terminal_service_client::TerminalServiceClient,
        window_service_client::WindowServiceClient,
    },
};
use std::{
    collections::{HashMap, VecDeque},
    future::pending,
};
use tokio::task::JoinHandle;
use tonic::{Code, Status};

pub(super) enum Sync {
    Enter,
    Update,
    Reconnect,
}

#[derive(Default)]
pub(super) struct Terminals {
    cache: HashMap<String, Terminal>,
    visible: Vec<String>,
    active: String,
    writer: Writer,
}

#[derive(Default)]
struct Writer {
    running: Option<JoinHandle<Result<(), Status>>>,
    queue: VecDeque<Vec<u8>>,
}

impl Writer {
    fn cancel(&mut self) -> bool {
        let queued = !self.queue.is_empty();
        self.queue.clear();
        if let Some(task) = self.running.take() {
            let pending = !task.is_finished();
            task.abort();
            return queued || pending;
        }
        queued
    }

    async fn wait(&mut self) -> Result<(), Status> {
        let Some(task) = &mut self.running else {
            return pending().await;
        };
        let result = task.await;
        self.running = None;
        result.map_err(|_| Status::aborted(strings::WRITE_FAILED))?
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Terminals {
    pub fn publish(&self, view: &mut View) {
        view.active = self.active.clone();
        view.panes = self
            .visible
            .iter()
            .filter_map(|id| self.cache.get(id).map(|t| t.pane.clone()))
            .collect();
    }

    pub fn forget(&mut self) {
        self.writer.cancel();
        for term in self.cache.values_mut() {
            term.pane.screen.lock().unwrap().term.selection = None;
        }
        self.visible.clear();
        self.active.clear();
    }

    pub async fn shutdown(&mut self, conn: &mut Connection, view: &mut View) {
        let _ = self.release(conn, view).await;
        for id in self.visible.drain(..) {
            let _ = detach(conn, &self.cache[&id].pane.target).await;
        }
    }

    async fn release(&mut self, conn: &mut Connection, view: &mut View) -> Result<(), Status> {
        if self.writer.cancel() {
            view.notice = Some(strings::CANCELLED.into());
        }
        let Some(t) = self.cache.get_mut(&std::mem::take(&mut self.active)) else {
            return Ok(());
        };
        release_grant(conn, t).await
    }

    pub async fn activate(
        &mut self,
        conn: &mut Connection,
        view: &mut View,
        id: &str,
    ) -> Result<(), Status> {
        if !self.visible.iter().any(|v| v == id) {
            return Ok(());
        }
        if self.active != id {
            self.release(conn, view).await?;
        }
        self.active = id.into();
        if view.mode == Mode::Attach {
            return Ok(());
        }
        self.acquire(conn, id, false).await
    }

    pub async fn drive_new_shell(&mut self, conn: &mut Connection, id: &str) -> Result<(), Status> {
        if self.active == id {
            self.acquire(conn, id, false).await?;
        }
        Ok(())
    }

    pub async fn change_control(
        &mut self,
        conn: &mut Connection,
        view: &mut View,
        target: &Target,
    ) -> Result<(), Status> {
        let Some(term) = self.cache.get_mut(&target.id) else {
            return Ok(());
        };
        if self.active != target.id || term.pane.target != *target {
            return Ok(());
        }
        if target.generation != 0 {
            if self.writer.cancel() {
                view.notice = Some(strings::CANCELLED.into());
            }
            return release_grant(conn, term).await;
        }
        let listed = WindowServiceClient::new(conn.channel.clone())
            .list_terminals(conn.identity.request(v1::ListTerminalsRequest {
                session: view.chrome.slug.clone(),
            }))
            .await?
            .into_inner();
        if !term.pane.ready()
            || !listed.terminals.iter().any(|info| {
                info.terminal_id == target.id
                    && info.lifetime == target.lifetime
                    && info.size.is_some()
            })
        {
            view.notice = Some(strings::IDLE.into());
            return Ok(());
        }
        self.acquire(conn, &target.id, true).await
    }

    async fn acquire(
        &mut self,
        conn: &mut Connection,
        id: &str,
        takeover: bool,
    ) -> Result<(), Status> {
        let term = self.cache.get_mut(id).unwrap();
        if term.pane.writable() || term.pane.exit.is_some() {
            return Ok(());
        }
        let target = term.pane.target.clone();
        let size = term.pane.screen.lock().unwrap().size;
        let request = v1::AcquireControlRequest {
            terminal_id: id.into(),
            lifetime: target.lifetime.clone(),
            size: Some(size.into()),
            takeover,
        };
        match TerminalServiceClient::new(conn.channel.clone())
            .acquire_control(conn.identity.request(request))
            .await
        {
            Ok(reply) => {
                let grant = reply.into_inner();
                term.acquired(grant);
            }
            Err(err) if err.code() == Code::AlreadyExists => (),
            Err(err) => return Err(err),
        }
        Ok(())
    }

    pub async fn sync(
        &mut self,
        conn: &mut Connection,
        view: &mut View,
        sync: Sync,
        selected: Option<&str>,
    ) -> Result<(), Status> {
        let enter = !matches!(sync, Sync::Update);
        let reconnect = matches!(sync, Sync::Reconnect);
        let conversation = view.chrome.terminal.clone();
        let mut wanted = Vec::new();
        if !conversation.is_empty() {
            wanted.push(conversation.clone());
        }
        if let Some(tab) = view
            .surfaces
            .tabs
            .iter()
            .find(|t| Some(t.id.as_str()) == view.selected_tab() && t.kind == "terminal")
        {
            wanted.push(tab.id.clone());
        }
        if enter
            && let Some(previous) = selected
            && !wanted.iter().any(|id| id == previous)
            && let Some(t) = self.cache.get(previous)
        {
            detach(conn, &t.pane.target).await?;
        }
        if !enter && selected.is_none() && wanted == self.visible {
            return Ok(());
        }
        let focus = if let Some(id) = selected.filter(|id| wanted.iter().any(|t| t == id)) {
            id.to_owned()
        } else if enter {
            conversation
        } else if wanted.contains(&self.active) {
            self.active.clone()
        } else if self
            .cache
            .get(&self.active)
            .is_some_and(|t| t.pane.exit.is_some())
        {
            conversation
        } else {
            String::new()
        };
        if focus != self.active {
            self.release(conn, view).await?;
        }
        for id in &self.visible {
            if !wanted.contains(id) {
                detach(conn, &self.cache[id].pane.target).await?;
            }
        }
        self.visible.retain(|id| wanted.contains(id));
        if wanted.is_empty() {
            return Ok(());
        }
        let listed = WindowServiceClient::new(conn.channel.clone())
            .list_terminals(conn.identity.request(v1::ListTerminalsRequest {
                session: String::new(),
            }))
            .await?
            .into_inner();
        self.cache
            .retain(|id, _| listed.terminals.iter().any(|info| info.terminal_id == *id));
        self.visible.retain(|id| self.cache.contains_key(id));
        for id in &wanted {
            let Some(info) = listed.terminals.iter().find(|t| t.terminal_id == *id) else {
                continue;
            };
            let size = info
                .size
                .as_ref()
                .and_then(Size::from_pty)
                .unwrap_or_default();
            if self
                .cache
                .get(id)
                .is_none_or(|t| t.pane.target.lifetime != info.lifetime)
            {
                self.cache.insert(
                    id.clone(),
                    Terminal::new(id.clone(), info.lifetime.clone(), size),
                );
                self.visible.retain(|v| v != id);
            }
            let t = self.cache.get_mut(id).unwrap();
            t.pane.started = info.size.is_some();
            if !self.visible.contains(id) {
                t.pane.screen.lock().unwrap().fit(size);
                attach(conn, t).await?;
                self.visible.push(id.clone());
                if reconnect || *id != focus || view.mode == Mode::Attach {
                    release_grant(conn, t).await?;
                }
            }
        }
        if reconnect {
            self.active = focus;
        } else if selected.is_some() || enter || self.active.is_empty() {
            self.activate(conn, view, &focus).await?;
        }
        Ok(())
    }

    pub async fn resize(
        &mut self,
        conn: &mut Connection,
        target: &Target,
        size: Size,
    ) -> Result<(), Status> {
        if !self.writable(target) {
            return Ok(());
        }
        let screen = &self.cache[&target.id].pane.screen;
        let request = v1::ResizeRequest {
            terminal_id: target.id.clone(),
            lifetime: target.lifetime.clone(),
            generation: target.generation,
            size: Some(size.into()),
        };
        match TerminalServiceClient::new(conn.channel.clone())
            .resize(conn.identity.request(request))
            .await
        {
            Ok(_) => screen.lock().unwrap().fit(size),
            Err(err) if stale(&err) => (),
            Err(err) => return Err(err),
        }
        Ok(())
    }

    fn writable(&self, target: &Target) -> bool {
        self.active == target.id
            && self
                .cache
                .get(&target.id)
                .is_some_and(|t| t.pane.target == *target && t.pane.writable())
    }

    pub fn write(&mut self, conn: &Connection, view: &mut View, target: &Target, data: Vec<u8>) {
        if !self.writable(target) {
            view.notice = Some(strings::CANCELLED.into());
        } else if self.writer.queue.len() >= 256 {
            view.notice = Some(strings::QUEUE_FULL.into());
        } else {
            self.writer.queue.push_back(data);
            self.start_write(conn);
        }
    }

    fn start_write(&mut self, conn: &Connection) {
        if self.writer.running.is_some() {
            return;
        }
        let Some(data) = self.writer.queue.pop_front() else {
            return;
        };
        let target = &self.cache[&self.active].pane.target;
        let request = conn.identity.request(v1::WriteRequest {
            terminal_id: target.id.clone(),
            lifetime: target.lifetime.clone(),
            generation: target.generation,
            data,
        });
        let mut api = TerminalServiceClient::new(conn.channel.clone());
        self.writer.running = Some(tokio::spawn(
            async move { api.write(request).await.map(|_| ()) },
        ));
    }

    pub async fn written(&mut self) -> Result<(), Status> {
        self.writer.wait().await
    }

    pub fn finish_write(&mut self, conn: &Connection, view: &mut View, result: Result<(), Status>) {
        if result.is_err() {
            self.writer.cancel();
            view.notice = Some(strings::WRITE_FAILED.into());
        } else {
            self.start_write(conn);
        }
    }

    pub async fn event(
        &mut self,
        conn: &mut Connection,
        view: &mut View,
        payload: &Payload,
    ) -> Result<bool, Status> {
        let (id, lifetime) = match payload {
            Payload::TerminalOutput(o) => (&o.terminal_id, &o.lifetime),
            Payload::TerminalControl(c) => (&c.terminal_id, &c.lifetime),
            Payload::TerminalExit(e) => (&e.terminal_id, &e.lifetime),
            _ => return Ok(false),
        };
        if !self.visible.contains(id) {
            return Ok(false);
        }
        let term = self.cache.get_mut(id).unwrap();
        if term.pane.target.lifetime != *lifetime {
            return Ok(false);
        }
        let generation = term.pane.target.generation;
        match payload {
            Payload::TerminalOutput(out) => match term.output(out) {
                Output::Skip => return Ok(false),
                Output::Gap => attach(conn, term).await?,
                Output::Parsed { ack, replies } => {
                    let target = term.pane.target.clone();
                    if let Some(offset) = ack {
                        TerminalServiceClient::new(conn.channel.clone())
                            .ack(conn.identity.request(v1::AckRequest {
                                terminal_id: id.clone(),
                                lifetime: lifetime.clone(),
                                offset,
                            }))
                            .await?;
                    }
                    if !replies.is_empty() {
                        self.write(conn, view, &target, replies);
                    }
                    return Ok(true);
                }
            },
            Payload::TerminalControl(c) => {
                term.control(c);
                if c.controlled {
                    term.pane.started = true;
                }
            }
            Payload::TerminalExit(e) => term.pane.exit = Some(e.code),
            _ => unreachable!(),
        }
        if id == &self.active
            && (generation != term.pane.target.generation || term.pane.exit.is_some())
            && self.writer.cancel()
        {
            view.notice = Some(strings::CANCELLED.into());
        }
        Ok(true)
    }
}

fn stale(error: &Status) -> bool {
    matches!(error.code(), Code::FailedPrecondition | Code::NotFound)
}

async fn attach(conn: &mut Connection, t: &mut Terminal) -> Result<(), Status> {
    let reply = TerminalServiceClient::new(conn.channel.clone())
        .attach(conn.identity.request(t.attach_request()))
        .await?
        .into_inner();
    t.attached(reply);
    Ok(())
}

async fn release_grant(conn: &mut Connection, term: &mut Terminal) -> Result<(), Status> {
    let generation = term.release();
    let target = &term.pane.target;
    if generation != 0 {
        let result = TerminalServiceClient::new(conn.channel.clone())
            .release_control(conn.identity.request(v1::ReleaseControlRequest {
                terminal_id: target.id.clone(),
                lifetime: target.lifetime.clone(),
                generation,
            }))
            .await;
        if let Err(error) = result
            && !stale(&error)
        {
            return Err(error);
        }
    }
    Ok(())
}

async fn detach(conn: &mut Connection, target: &Target) -> Result<(), Status> {
    let result = TerminalServiceClient::new(conn.channel.clone())
        .detach(conn.identity.request(v1::DetachRequest {
            terminal_id: target.id.clone(),
            lifetime: target.lifetime.clone(),
        }))
        .await;
    if let Err(err) = result
        && !stale(&err)
    {
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn leaving_a_blocked_writer_cancels_both_running_and_queued_input() {
        let task = tokio::spawn(pending());
        let handle = task.abort_handle();
        let mut writer = Writer {
            running: Some(task),
            queue: VecDeque::from([vec![1]]),
        };
        assert!(writer.cancel());
        tokio::task::yield_now().await;
        assert!(handle.is_finished());
        assert!(writer.queue.is_empty());
        assert!(writer.running.is_none());
    }
}
