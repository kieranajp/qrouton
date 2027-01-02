use super::{Action, Ask, Review, Scope, View, review};
use crate::{
    artifacts::Kind,
    input::Mouse,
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
    future::poll_fn,
    task::Poll,
};
use tokio::task::JoinHandle;
use tonic::{Code, Status};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Change {
    Ignored,
    Screen,
    Structural,
}

pub(super) trait TerminalRpc {
    async fn list(&mut self) -> Result<Vec<v1::SessionTerminal>, Status>;
    async fn attach(&mut self, request: v1::AttachRequest) -> Result<v1::AttachResponse, Status>;
    async fn acquire(
        &mut self,
        request: v1::AcquireControlRequest,
    ) -> Result<v1::AcquireControlResponse, Status>;
    async fn release(&mut self, request: v1::ReleaseControlRequest) -> Result<(), Status>;
    async fn detach(&mut self, request: v1::DetachRequest) -> Result<(), Status>;
    async fn ack(&mut self, request: v1::AckRequest) -> Result<(), Status>;
    fn write(&self, request: v1::WriteRequest) -> JoinHandle<Result<(), Status>>;
    fn guide(&self, ask: Ask, target: Target) -> JoinHandle<Result<(), Status>>;
    fn send(
        &self,
        window_id: String,
        target: Target,
        kind: Kind,
    ) -> impl Future<Output = Result<(), Status>> + Send + 'static;
}

impl TerminalRpc for Connection {
    async fn list(&mut self) -> Result<Vec<v1::SessionTerminal>, Status> {
        Ok(WindowServiceClient::new(self.channel.clone())
            .list_terminals(self.identity.request(v1::ListTerminalsRequest {
                session: String::new(),
            }))
            .await?
            .into_inner()
            .terminals)
    }
    async fn attach(&mut self, request: v1::AttachRequest) -> Result<v1::AttachResponse, Status> {
        Ok(TerminalServiceClient::new(self.channel.clone())
            .attach(self.identity.request(request))
            .await?
            .into_inner())
    }
    async fn acquire(
        &mut self,
        request: v1::AcquireControlRequest,
    ) -> Result<v1::AcquireControlResponse, Status> {
        Ok(TerminalServiceClient::new(self.channel.clone())
            .acquire_control(self.identity.request(request))
            .await?
            .into_inner())
    }
    async fn release(&mut self, request: v1::ReleaseControlRequest) -> Result<(), Status> {
        TerminalServiceClient::new(self.channel.clone())
            .release_control(self.identity.request(request))
            .await
            .map(|_| ())
    }
    async fn detach(&mut self, request: v1::DetachRequest) -> Result<(), Status> {
        TerminalServiceClient::new(self.channel.clone())
            .detach(self.identity.request(request))
            .await
            .map(|_| ())
    }
    async fn ack(&mut self, request: v1::AckRequest) -> Result<(), Status> {
        TerminalServiceClient::new(self.channel.clone())
            .ack(self.identity.request(request))
            .await
            .map(|_| ())
    }
    fn send(
        &self,
        window_id: String,
        target: Target,
        kind: Kind,
    ) -> impl Future<Output = Result<(), Status>> + Send + 'static {
        review::send(self, window_id, target, kind)
    }
    fn write(&self, request: v1::WriteRequest) -> JoinHandle<Result<(), Status>> {
        let request = self.identity.request(request);
        let mut api = TerminalServiceClient::new(self.channel.clone());
        tokio::spawn(async move { api.write(request).await.map(|_| ()) })
    }
    fn guide(&self, ask: Ask, target: Target) -> JoinHandle<Result<(), Status>> {
        ask.dispatch(self, target)
    }
}

pub(super) enum Sync {
    Enter,
    Update,
    Reconnect,
}

#[derive(Default)]
pub(super) struct Terminals {
    cache: HashMap<String, Terminal>,
    visible: Vec<String>,
    pending_detach: Vec<Target>,
    active: String,
    writers: HashMap<String, Writer>,
}

#[derive(Default)]
struct Writer {
    running: Option<JoinHandle<Result<(), Status>>>,
    background: bool,
    queue: VecDeque<(Target, Input)>,
}

enum Input {
    Reply(Vec<u8>),
    Mouse(Mouse),
    Bytes(Vec<u8>),
    Send(Scope, review::Request),
    Guide(Scope, Ask),
}

impl Input {
    fn background(&self) -> bool {
        matches!(self, Self::Reply(_) | Self::Mouse(_))
    }

    fn motion(&self) -> bool {
        matches!(self, Self::Mouse(report) if report.motion)
    }
}

/// Stops a write, and says whether it may not have arrived.
fn uncertain(mut task: JoinHandle<Result<(), Status>>) -> bool {
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let arrived = matches!(
        std::pin::Pin::new(&mut task).poll(&mut cx),
        Poll::Ready(Ok(Ok(())))
    );
    task.abort();
    !arrived
}

impl Writer {
    fn cancel(&mut self) -> bool {
        let queued = !self.queue.is_empty();
        self.queue.clear();
        self.running.take().is_some_and(uncertain) || queued
    }

    fn cancel_user(&mut self) -> bool {
        let queued = self.queue.len();
        self.queue.retain(|(_, input)| input.background());
        let mut cancelled = queued != self.queue.len();
        if !self.background
            && let Some(task) = self.running.take()
        {
            cancelled |= uncertain(task);
        }
        cancelled
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Terminals {
    pub async fn action(
        &mut self,
        conn: &mut impl TerminalRpc,
        view: &mut View,
        scope: Scope,
        action: Action,
    ) -> Result<(), Status> {
        let result = match action {
            Action::Write(source, data) if !data.is_empty() => {
                if let Some(target) = self.user_target(conn, view, &source).await? {
                    self.write(conn, view, &target, data);
                }
                return Ok(());
            }
            Action::Mouse(target, report) => {
                self.enqueue(conn, view, target, Input::Mouse(report));
                return Ok(());
            }
            Action::Click(source) => {
                self.user_target(conn, view, &source).await?;
                return Ok(());
            }
            Action::Review(request, Review::Send(source)) => {
                if source.generation == 0
                    && (source.id != view.chrome.terminal || !request.eligible(view))
                {
                    return Ok(());
                }
                if let Some(target) = self.take(conn, view, &source).await? {
                    self.send(conn, view, scope, target, request);
                }
                return Ok(());
            }
            Action::Guide(ask) => return self.guide(conn, view, scope, ask).await,
            Action::Activate(target)
                if view
                    .panes
                    .iter()
                    .any(|p| p.target.id == target.id && p.target.lifetime == target.lifetime) =>
            {
                view.notice = None;
                self.activate(conn, view, &target.id).await
            }
            _ => return Ok(()),
        };
        view.command_result(result)?;
        Ok(())
    }

    pub fn publish(&self, view: &mut View) {
        view.active = self.active.clone();
        view.panes = self
            .visible
            .iter()
            .filter_map(|id| self.cache.get(id).map(|t| t.pane.clone()))
            .collect();
    }

    pub fn forget(&mut self) {
        self.writers.clear();
        for term in self.cache.values_mut() {
            term.release();
            term.pane.screen.lock().unwrap().term.selection = None;
        }
        self.visible.clear();
        self.active.clear();
    }

    pub async fn shutdown(&mut self, conn: &mut impl TerminalRpc, view: &mut View) {
        for writer in self.writers.values_mut() {
            if writer.cancel_user() {
                view.notice = Some(strings::CANCELLED.into());
            }
        }
        self.writers.clear();
        self.drop_active(view);
        self.pending_detach.extend(
            self.visible
                .drain(..)
                .map(|id| self.cache[&id].pane.target.clone()),
        );
        for target in &self.pending_detach {
            let _ = detach(conn, target).await;
        }
    }

    async fn activate(
        &mut self,
        conn: &mut impl TerminalRpc,
        view: &mut View,
        id: &str,
    ) -> Result<(), Status> {
        if !self.visible.iter().any(|v| v == id) {
            return Ok(());
        }
        if let Err(error) = self.acquire(conn, id, false).await {
            if id == view.chrome.terminal {
                return Err(error);
            }
            if error.code() == Code::NotFound {
                self.remove_missing(view, id);
            }
            view.command_result::<()>(Err(error))?;
            return Ok(());
        }
        if self.active != id {
            let previous = self.drop_active(view);
            self.active = id.into();
            self.start_write(conn, view, &previous);
        }
        Ok(())
    }

    /// Takes control of the agent's terminal, then asks from there. The keyboard stays where it is.
    async fn guide(
        &mut self,
        conn: &mut impl TerminalRpc,
        view: &mut View,
        scope: Scope,
        ask: Ask,
    ) -> Result<(), Status> {
        let id = view.chrome.terminal.clone();
        let pane = |this: &Self| this.cache.get(&id).map(|t| t.pane.clone());
        if ask.slug != view.chrome.slug || !pane(self).is_some_and(|p| p.accepts_input()) {
            ask.refuse(strings::NO_AGENT);
            return Ok(());
        }
        let acquired = self.acquire(conn, &id, true).await;
        self.publish(view);
        match pane(self).filter(|p| p.writable()) {
            Some(pane) if acquired.is_ok() => {
                self.enqueue(conn, view, pane.target, Input::Guide(scope, ask));
            }
            _ => ask.refuse(match &acquired {
                Err(error) => error.message(),
                Ok(()) => strings::NO_AGENT,
            }),
        }
        view.command_result(acquired)?;
        Ok(())
    }

    async fn user_target(
        &mut self,
        conn: &mut impl TerminalRpc,
        view: &mut View,
        source: &Target,
    ) -> Result<Option<Target>, Status> {
        if self.active != source.id {
            view.notice = Some(strings::CANCELLED.into());
            return Ok(None);
        }
        self.take(conn, view, source).await
    }

    /// Takes control of a terminal, and leaves the keyboard where it is.
    async fn take(
        &mut self,
        conn: &mut impl TerminalRpc,
        view: &mut View,
        source: &Target,
    ) -> Result<Option<Target>, Status> {
        if !self
            .cache
            .get(&source.id)
            .is_some_and(|t| t.pane.accepts_input() && t.pane.accepts_source(source))
        {
            view.notice = Some(strings::CANCELLED.into());
            return Ok(None);
        }
        if !self.cache[&source.id].pane.writable() {
            view.notice = None;
            let result = self.acquire(conn, &source.id, true).await;
            if view.command_result(result)?.is_none() {
                return Ok(None);
            }
            self.publish(view);
        }
        Ok(Some(self.cache[&source.id].pane.target.clone()))
    }

    async fn acquire(
        &mut self,
        conn: &mut impl TerminalRpc,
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
        match conn.acquire(request).await {
            Ok(grant) => term.acquired(grant),
            Err(err) if !takeover && err.code() == Code::AlreadyExists => (),
            Err(err) => return Err(err),
        }
        Ok(())
    }

    pub async fn sync(
        &mut self,
        conn: &mut impl TerminalRpc,
        view: &mut View,
        sync: Sync,
        selected: Option<&str>,
    ) -> Result<(), Status> {
        let enter = matches!(sync, Sync::Enter | Sync::Reconnect);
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
        if reconnect {
            // The daemon can retain both grants through a broken connection.
            while let Some(target) = self.pending_detach.last() {
                if let Err(err) = detach(conn, target).await
                    && !stale(&err)
                {
                    return Err(err);
                }
                self.pending_detach.pop();
            }
        }
        if !enter && selected.is_none() && wanted == self.visible {
            return Ok(());
        }
        // Only the person moves the keyboard. If something else hides the terminal they type in,
        // no terminal has it.
        let focus = if let Some(id) = selected.filter(|id| wanted.iter().any(|t| t == id)) {
            id.to_owned()
        } else if enter && selected.is_none() {
            conversation
        } else if wanted.contains(&self.active) {
            self.active.clone()
        } else {
            String::new()
        };
        if !wanted.contains(&self.active) {
            self.drop_active(view);
        }
        for id in &self.visible {
            if !wanted.contains(id) {
                self.writers.remove(id);
                let term = self.cache.get_mut(id).unwrap();
                if let Err(err) = detach(conn, &term.pane.target).await {
                    if !stale(&err) {
                        return Err(err);
                    }
                    if err.code() == Code::FailedPrecondition && term.pane.writable() {
                        self.pending_detach.push(term.pane.target.clone());
                    }
                }
                term.release();
            }
        }
        self.visible.retain(|id| wanted.contains(id));
        if wanted.is_empty() {
            return Ok(());
        }
        let listed = conn.list().await?;
        self.cache.retain(|id, term| {
            listed
                .iter()
                .any(|info| info.terminal_id == *id && info.lifetime == term.pane.target.lifetime)
        });
        self.visible.retain(|id| self.cache.contains_key(id));
        self.writers.retain(|id, _| self.visible.contains(id));
        if !self.active.is_empty() && !self.cache.contains_key(&self.active) {
            self.drop_active(view);
        }
        for id in &wanted {
            let Some(info) = listed.iter().find(|t| t.terminal_id == *id) else {
                continue;
            };
            let size = info
                .size
                .as_ref()
                .and_then(Size::from_pty)
                .unwrap_or_default();
            let t = self
                .cache
                .entry(id.clone())
                .or_insert_with(|| Terminal::new(id.clone(), info.lifetime.clone(), size));
            t.pane.ground = if *id == view.chrome.terminal {
                crate::theme::CHROME
            } else {
                crate::theme::SHELL
            };
            t.pane.started = info.size.is_some();
            if !self.visible.contains(id) {
                t.pane.screen.lock().unwrap().fit(size);
                if !attach(conn, t, &view.chrome.terminal).await? {
                    self.remove_missing(view, id);
                    continue;
                }
                self.visible.push(id.clone());
                if reconnect || *id != focus {
                    release_grant(conn, t).await?;
                }
            }
        }
        if !self.visible.contains(&focus) || (!enter && selected.is_some_and(|id| id != focus)) {
            return Ok(());
        }
        if reconnect {
            self.active = focus;
        } else if selected.is_some() || enter || self.active.is_empty() {
            self.activate(conn, view, &focus).await?;
        }
        Ok(())
    }

    fn drop_active(&mut self, view: &mut View) -> String {
        view.terminal_focus += 1;
        if self
            .writers
            .get_mut(&self.active)
            .is_some_and(Writer::cancel_user)
        {
            view.notice = Some(strings::CANCELLED.into());
        }
        std::mem::take(&mut self.active)
    }

    fn remove_missing(&mut self, view: &mut View, id: &str) {
        self.visible.retain(|v| v != id);
        self.cache.remove(id);
        if self.active == id {
            self.drop_active(view);
        }
        self.writers.remove(id);
    }

    pub async fn resize_driver(
        &mut self,
        conn: &mut Connection,
        view: &mut View,
        target: &Target,
        size: Size,
    ) -> Result<(), Status> {
        match self.resize(conn, target, size).await {
            Err(err) if !qrouton_rpc::transient(&err) => {
                view.notice = Some(strings::RESIZE_FAILED.into());
                Ok(())
            }
            result => result,
        }
    }

    async fn resize(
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
        self.visible.contains(&target.id)
            && self
                .cache
                .get(&target.id)
                .is_some_and(|t| t.pane.target == *target && t.pane.writable())
    }

    pub fn write(
        &mut self,
        conn: &impl TerminalRpc,
        view: &mut View,
        target: &Target,
        data: Vec<u8>,
    ) -> bool {
        self.enqueue(conn, view, target.clone(), Input::Bytes(data))
    }

    pub(super) fn send(
        &mut self,
        conn: &impl TerminalRpc,
        view: &mut View,
        scope: Scope,
        target: Target,
        request: review::Request,
    ) {
        self.enqueue(conn, view, target, Input::Send(scope, request));
    }

    fn accepts(&self, target: &Target, input: &Input) -> bool {
        self.writable(target)
            && match input {
                Input::Mouse(report) => {
                    let pane = &self.cache[&target.id].pane;
                    pane.ready() && pane.screen.lock().unwrap().mouse_epoch == report.epoch
                }
                // These go to the agent wherever the keyboard is.
                Input::Send(..) | Input::Guide(..) => true,
                _ => input.background() || self.active == target.id,
            }
    }

    fn enqueue(
        &mut self,
        conn: &impl TerminalRpc,
        view: &mut View,
        target: Target,
        input: Input,
    ) -> bool {
        if !self.accepts(&target, &input) {
            if !matches!(input, Input::Mouse(_)) {
                view.notice = Some(strings::CANCELLED.into());
            }
            return false;
        }
        let writer = self.writers.entry(target.id.clone()).or_default();
        if input.motion()
            && let Some((queued, last)) = writer.queue.back_mut()
            && *queued == target
            && last.motion()
        {
            *last = input;
            return true;
        }
        if writer.queue.len() >= 256 {
            if !input.motion() {
                view.notice = Some(strings::QUEUE_FULL.into());
            }
        } else {
            writer.queue.push_back((target.clone(), input));
            self.start_write(conn, view, &target.id);
            return true;
        }
        false
    }

    fn start_write(&mut self, conn: &impl TerminalRpc, view: &View, id: &str) {
        while let Some(writer) = self.writers.get_mut(id).filter(|w| w.running.is_none()) {
            let Some((target, input)) = writer.queue.pop_front() else {
                return;
            };
            if !self.accepts(&target, &input) {
                if let Input::Guide(_, ask) = input {
                    ask.refuse(strings::CANCELLED);
                }
                continue;
            }
            let writer = self.writers.get_mut(id).unwrap();
            writer.background = input.background();
            writer.running = match input {
                Input::Bytes(data) | Input::Reply(data) | Input::Mouse(Mouse { data, .. }) => {
                    Some(conn.write(v1::WriteRequest {
                        terminal_id: target.id,
                        lifetime: target.lifetime,
                        generation: target.generation,
                        data,
                    }))
                }
                Input::Send(scope, request) if scope.matches(view) => {
                    request.dispatch(conn, view, target)
                }
                Input::Guide(scope, ask) if scope.matches(view) => Some(conn.guide(ask, target)),
                Input::Guide(_, ask) => {
                    ask.refuse(strings::CANCELLED);
                    None
                }
                Input::Send(..) => None,
            };
        }
    }

    pub async fn written(&mut self) -> (String, Result<(), Status>) {
        poll_fn(|cx| {
            for (id, writer) in &mut self.writers {
                if let Some(task) = &mut writer.running
                    && let Poll::Ready(result) = std::pin::Pin::new(task).poll(cx)
                {
                    writer.running = None;
                    return Poll::Ready((
                        id.clone(),
                        result.unwrap_or_else(|_| Err(Status::aborted(strings::WRITE_FAILED))),
                    ));
                }
            }
            Poll::Pending
        })
        .await
    }

    pub fn finish_write(
        &mut self,
        conn: &impl TerminalRpc,
        view: &mut View,
        (id, result): (String, Result<(), Status>),
    ) -> Change {
        if result.is_err() {
            self.writers.remove(&id);
            view.notice = Some(strings::WRITE_FAILED.into());
            Change::Structural
        } else {
            self.start_write(conn, view, &id);
            Change::Ignored
        }
    }

    pub async fn event(
        &mut self,
        conn: &mut impl TerminalRpc,
        view: &mut View,
        payload: &Payload,
    ) -> Result<Change, Status> {
        let (id, lifetime) = match payload {
            Payload::TerminalOutput(o) => (&o.terminal_id, &o.lifetime),
            Payload::TerminalControl(c) => (&c.terminal_id, &c.lifetime),
            Payload::TerminalExit(e) => (&e.terminal_id, &e.lifetime),
            _ => return Ok(Change::Ignored),
        };
        if !self.visible.contains(id) {
            return Ok(Change::Ignored);
        }
        let term = self.cache.get_mut(id).unwrap();
        if term.pane.target.lifetime != *lifetime {
            return Ok(Change::Ignored);
        }
        let generation = term.pane.target.generation;
        let mut reply = None;
        let mut change = Change::Structural;
        match payload {
            Payload::TerminalOutput(out) => match term.output(out) {
                Output::Skip => return Ok(Change::Ignored),
                Output::Gap => {
                    if !attach(conn, term, &view.chrome.terminal).await? {
                        self.remove_missing(view, id);
                        return Ok(Change::Structural);
                    }
                }
                Output::Parsed {
                    ack,
                    replies,
                    structural,
                } => {
                    if let Some(offset) = ack {
                        conn.ack(v1::AckRequest {
                            terminal_id: id.clone(),
                            lifetime: lifetime.clone(),
                            offset,
                        })
                        .await?;
                    }
                    if !replies.is_empty() {
                        reply = Some((term.pane.target.clone(), replies));
                    }
                    if !structural {
                        change = Change::Screen;
                    }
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
        if (generation != term.pane.target.generation || term.pane.exit.is_some())
            && self.writers.remove(id).is_some_and(|mut w| w.cancel())
        {
            view.notice = Some(strings::CANCELLED.into());
        }
        if let Some((target, bytes)) = reply
            && !self.enqueue(conn, view, target, Input::Reply(bytes))
        {
            return Ok(Change::Structural);
        }
        Ok(change)
    }
}

fn stale(error: &Status) -> bool {
    matches!(error.code(), Code::FailedPrecondition | Code::NotFound)
}

async fn attach(
    conn: &mut impl TerminalRpc,
    t: &mut Terminal,
    conversation: &str,
) -> Result<bool, Status> {
    match conn.attach(t.attach_request()).await {
        Ok(reply) => {
            t.attached(reply);
            Ok(true)
        }
        Err(err) if err.code() == Code::NotFound && t.pane.target.id != conversation => Ok(false),
        Err(err) => Err(err),
    }
}

async fn release_grant(conn: &mut impl TerminalRpc, term: &mut Terminal) -> Result<(), Status> {
    let generation = term.release();
    let target = &term.pane.target;
    if generation != 0 {
        let result = conn
            .release(v1::ReleaseControlRequest {
                terminal_id: target.id.clone(),
                lifetime: target.lifetime.clone(),
                generation,
            })
            .await;
        if let Err(error) = result
            && !stale(&error)
        {
            return Err(error);
        }
    }
    Ok(())
}

async fn detach(conn: &mut impl TerminalRpc, target: &Target) -> Result<(), Status> {
    conn.detach(v1::DetachRequest {
        terminal_id: target.id.clone(),
        lifetime: target.lifetime.clone(),
    })
    .await
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{Review, channels};
    use super::*;
    use std::future::pending;
    use tokio::sync::{mpsc, oneshot};

    fn grant() -> Target {
        Target {
            id: "provider".into(),
            lifetime: "original".into(),
            generation: 3,
            revision: 3,
        }
    }

    #[tokio::test]
    async fn leaving_a_blocked_writer_cancels_both_running_and_queued_input() {
        let task = tokio::spawn(pending());
        let handle = task.abort_handle();
        let mut writer = Writer {
            running: Some(task),
            background: false,
            queue: VecDeque::from([(grant(), Input::Bytes(vec![1]))]),
        };
        assert!(writer.cancel());
        tokio::task::yield_now().await;
        assert!(handle.is_finished());
        assert!(writer.queue.is_empty());
        assert!(writer.running.is_none());
    }
    type Gate = oneshot::Sender<Result<(), Status>>;

    #[derive(Default)]
    pub struct Listing {
        writes: std::sync::Mutex<VecDeque<(Vec<u8>, Gate)>>,
        pub credits: Vec<u64>,
        detached: Vec<String>,
        tab: String,
        failure: Option<Code>,
        acquire_failure: Option<Code>,
        takeover: Option<v1::AcquireControlResponse>,
    }

    impl Listing {
        fn gate(&self, bytes: Vec<u8>) -> impl Future<Output = Result<(), Status>> + use<> {
            let (done, wait) = oneshot::channel();
            self.writes.lock().unwrap().push_back((bytes, done));
            async move { wait.await.unwrap() }
        }

        fn only_call(&self, expected: &[u8]) -> Gate {
            let mut calls = self.writes.lock().unwrap();
            assert_eq!(calls.len(), 1);
            let (bytes, gate) = calls.pop_front().unwrap();
            assert_eq!(bytes, expected);
            gate
        }
    }

    impl TerminalRpc for Listing {
        async fn list(&mut self) -> Result<Vec<v1::SessionTerminal>, Status> {
            Ok([("provider", "original"), ("tab", self.tab.as_str())]
                .into_iter()
                .map(|(id, lifetime)| v1::SessionTerminal {
                    terminal_id: id.into(),
                    lifetime: lifetime.into(),
                    size: Some(Size::default().into()),
                    ..Default::default()
                })
                .collect())
        }
        async fn attach(&mut self, req: v1::AttachRequest) -> Result<v1::AttachResponse, Status> {
            if let Some(code) = self.failure {
                return Err(Status::new(code, "attachment failed"));
            }
            Ok(v1::AttachResponse {
                lifetime: req.lifetime,
                ..Default::default()
            })
        }
        async fn acquire(
            &mut self,
            req: v1::AcquireControlRequest,
        ) -> Result<v1::AcquireControlResponse, Status> {
            if let Some(grant) = self.takeover.take() {
                assert!(req.takeover);
                assert_eq!(req.terminal_id, "provider");
                assert_eq!(req.lifetime, "original");
                return Ok(grant);
            }
            Err(Status::new(
                self.acquire_failure.expect("unexpected control transfer"),
                "acquire failed",
            ))
        }
        async fn release(&mut self, _: v1::ReleaseControlRequest) -> Result<(), Status> {
            panic!("unexpected release")
        }
        async fn detach(&mut self, req: v1::DetachRequest) -> Result<(), Status> {
            if let Some(code) = self.failure {
                return Err(Status::new(code, "offline"));
            }
            self.detached.push(req.terminal_id);
            Ok(())
        }
        async fn ack(&mut self, req: v1::AckRequest) -> Result<(), Status> {
            self.credits.push(req.offset);
            Ok(())
        }
        fn write(&self, req: v1::WriteRequest) -> JoinHandle<Result<(), Status>> {
            assert_eq!(
                (req.terminal_id, req.lifetime, req.generation),
                (grant().id, grant().lifetime, grant().generation)
            );
            tokio::spawn(self.gate(req.data))
        }

        fn guide(&self, ask: Ask, target: Target) -> JoinHandle<Result<(), Status>> {
            let gate = self.gate(format!("guide {} {}", target.id, target.generation).into());
            tokio::spawn(async move {
                ask.answer(gate.await);
                Ok(())
            })
        }

        fn send(
            &self,
            id: String,
            target: Target,
            kind: Kind,
        ) -> impl Future<Output = Result<(), Status>> + Send + 'static {
            assert_eq!(target, grant());
            assert_eq!(id, "review");
            assert_eq!(kind, Kind::Todo);
            self.gate(b"Send".to_vec())
        }
    }

    fn provider_and_tab() -> (Terminals, View, Listing) {
        let mut terms = Terminals::default();
        let mut provider = Terminal::new("provider".into(), "original".into(), Size::default());
        provider.pane.target = grant();
        terms.cache.insert("provider".into(), provider);
        terms.visible.push("provider".into());
        terms.active = "provider".into();
        let writer = terms.writers.entry("provider".into()).or_default();
        writer.running = Some(tokio::spawn(pending()));
        writer.queue.push_back((
            terms.cache["provider"].pane.target.clone(),
            Input::Bytes(b"first".to_vec()),
        ));
        let mut view = View {
            mode: crate::session::Mode::Fixture,
            status: super::super::State::Connected,
            ..Default::default()
        };
        view.chrome.terminal = "provider".into();
        view.surfaces.tabs.push(v1::Tab {
            id: "tab".into(),
            kind: "terminal".into(),
            ..Default::default()
        });
        let rpc = Listing {
            tab: "old".into(),
            failure: Some(Code::NotFound),
            ..Default::default()
        };
        (terms, view, rpc)
    }

    fn review_fixture() -> (Terminals, View, Listing) {
        let (mut terms, mut view, rpc) = provider_and_tab();
        terms.writers.clear();
        terms
            .cache
            .get_mut("provider")
            .unwrap()
            .output(&v1::TerminalOutput {
                terminal_id: "provider".into(),
                lifetime: "original".into(),
                replay: true,
                data: vec![b'x'],
                ..Default::default()
            });
        terms.publish(&mut view);
        view.surfaces.selected = "review".into();
        view.documents.insert(
            "review".into(),
            v1::Document {
                source: "T1.md".into(),
                hash: "saved".into(),
                kind: Some("TODO".into()),
                format: "markdown".into(),
                text: "- [x] Ship".into(),
                ..Default::default()
            }
            .into(),
        );
        (terms, view, rpc)
    }

    fn send(
        terms: &mut Terminals,
        view: &mut View,
        rpc: &Listing,
    ) -> oneshot::Receiver<review::Receipt> {
        let (mut commands, _, _task) = channels(
            std::path::PathBuf::new().into(),
            crate::session::Mode::Fixture,
        );
        let (actions, mut sent) = mpsc::channel(1);
        commands.actions = actions;
        let receipt = commands.review(view, "review", Review::Send(grant()));
        let cmd = sent.try_recv().unwrap();
        let Action::Review(request, Review::Send(target)) = cmd.action else {
            panic!()
        };
        terms.send(rpc, view, cmd.scope, target, request);
        receipt
    }

    async fn complete(terms: &mut Terminals, view: &mut View, rpc: &Listing, bytes: &[u8]) {
        rpc.only_call(bytes).send(Ok(())).unwrap();
        let result = terms.written().await;
        // Publishing here would copy the whole view for every hovered cell.
        assert_eq!(terms.finish_write(rpc, view, result), Change::Ignored);
    }

    fn guide(view: &View) -> (Action, Scope, oneshot::Receiver<Result<(), Status>>) {
        let (mut commands, _, _task) = channels(
            std::path::PathBuf::new().into(),
            crate::session::Mode::Fixture,
        );
        let (actions, mut sent) = mpsc::channel(1);
        commands.actions = actions;
        let answer = commands.ask_for_summary(view, view.chrome.slug.clone(), Default::default());
        let cmd = sent.try_recv().unwrap();
        (cmd.action, cmd.scope, answer)
    }

    // Catches the request going to the shell in front, moving the keyboard to the agent, or
    // overtaking keys typed before it.
    #[tokio::test]
    async fn guiding_takes_the_agents_terminal_and_leaves_the_keyboard_alone() {
        let (mut terms, mut view, mut rpc) = review_fixture();
        assert!(terms.write(&rpc, &mut view, &grant(), b"typed".to_vec()));
        terms.active = "tab".into();
        let (action, scope, answer) = guide(&view);
        terms
            .action(&mut rpc, &mut view, scope, action)
            .await
            .unwrap();
        complete(&mut terms, &mut view, &rpc, b"typed").await;
        assert_eq!(terms.active, "tab");
        rpc.only_call(b"guide provider 3")
            .send(Err(Status::failed_precondition("The agent is working.")))
            .unwrap();
        assert_eq!(
            answer.await.unwrap().unwrap_err().message(),
            "The agent is working."
        );
        let result = terms.written().await;
        terms.finish_write(&rpc, &mut view, result);
        assert_eq!(view.notice, None);
    }

    // Catches Send refusing while a shell has the keyboard, going to that shell, or moving the
    // keyboard. The agent's terminal is this window's in one case and another's in the other.
    #[tokio::test]
    async fn a_send_reaches_the_agent_while_a_shell_has_the_keyboard() {
        for ours in [true, false] {
            let (mut terms, mut view, mut rpc) = review_fixture();
            if !ours {
                let provider = terms.cache.get_mut("provider").unwrap();
                provider.release();
                provider.pane.started = true;
                rpc.takeover = Some(v1::AcquireControlResponse {
                    generation: grant().generation,
                    revision: grant().revision,
                });
            }
            terms.active = "tab".into();
            terms.publish(&mut view);
            let target = view.send_target().unwrap().clone();
            let (mut commands, _, _task) = channels(
                std::path::PathBuf::new().into(),
                crate::session::Mode::Fixture,
            );
            let (actions, mut sent) = mpsc::channel(1);
            commands.actions = actions;
            let mut receipt = commands.review(&view, "review", Review::Send(target));
            let cmd = sent.try_recv().unwrap();
            terms
                .action(&mut rpc, &mut view, cmd.scope, cmd.action)
                .await
                .unwrap();
            assert_eq!(terms.active, "tab");
            assert!(receipt.try_recv().is_err(), "answered early");
            let (data, reply) = rpc
                .writes
                .lock()
                .unwrap()
                .pop_front()
                .expect("nothing was sent");
            // The stand-in checks that it is for the agent's terminal.
            assert_eq!(data, b"Send");
            reply.send(Ok(())).unwrap();
            assert!(receipt.await.unwrap().is_ok());
        }
    }

    // Catches a request sent without control, or a refusal reported as maybe sent.
    #[tokio::test]
    async fn guiding_takes_control_first_and_sends_nothing_without_it() {
        for taken in [true, false] {
            let (mut terms, mut view, mut rpc) = review_fixture();
            let provider = terms.cache.get_mut("provider").unwrap();
            provider.release();
            provider.pane.started = true;
            if taken {
                rpc.takeover = Some(v1::AcquireControlResponse {
                    generation: 9,
                    revision: 9,
                });
            } else {
                rpc.acquire_failure = Some(Code::FailedPrecondition);
            }
            let (action, scope, answer) = guide(&view);
            terms
                .action(&mut rpc, &mut view, scope, action)
                .await
                .unwrap();
            if taken {
                rpc.only_call(b"guide provider 9").send(Ok(())).unwrap();
                assert!(answer.await.unwrap().is_ok());
            } else {
                assert!(rpc.writes.lock().unwrap().is_empty());
                assert_eq!(
                    answer.await.unwrap().unwrap_err().code(),
                    Code::FailedPrecondition
                );
            }
        }
    }

    // Catches a dropped connection that loses typing without a word, and a warning
    // about nothing.
    #[tokio::test]
    async fn a_disconnect_warns_only_when_typed_input_may_be_lost() {
        for (input, warns) in [
            (Some(Input::Bytes(vec![1])), true),
            (Some(Input::Reply(vec![1])), false),
            (None, false),
        ] {
            for behind in [false, true] {
                let (mut terms, mut view, mut rpc) = review_fixture();
                view.notice = None;
                if behind {
                    terms.enqueue(&rpc, &mut view, grant(), Input::Reply(vec![0]));
                }
                let input = match &input {
                    Some(Input::Bytes(data)) => Some(Input::Bytes(data.clone())),
                    Some(Input::Reply(data)) => Some(Input::Reply(data.clone())),
                    _ => None,
                };
                if let Some(input) = input {
                    assert!(terms.enqueue(&rpc, &mut view, grant(), input));
                }
                terms.shutdown(&mut rpc, &mut view).await;
                let want = warns.then_some(strings::CANCELLED);
                assert_eq!(view.notice.as_deref(), want, "behind {behind}");
            }
        }
    }

    // Catches a write that failed with its connection being taken for one that arrived.
    #[tokio::test]
    async fn a_write_that_failed_before_the_disconnect_was_seen_still_warns() {
        for (result, warns) in [(Ok(()), false), (Err(Status::unavailable("lost")), true)] {
            let (mut terms, mut view, mut rpc) = review_fixture();
            view.notice = None;
            assert!(terms.write(&rpc, &mut view, &grant(), vec![1]));
            rpc.only_call(&[1]).send(result).unwrap();
            let writer = &terms.writers[&grant().id];
            while !writer.running.as_ref().unwrap().is_finished() {
                tokio::task::yield_now().await;
            }
            terms.shutdown(&mut rpc, &mut view).await;
            let want = warns.then_some(strings::CANCELLED);
            assert_eq!(view.notice.as_deref(), want);
        }
    }

    #[tokio::test]
    async fn reconnect_detaches_a_hidden_shell_even_when_the_provider_had_focus() {
        for code in [Code::Unavailable, Code::FailedPrecondition] {
            let (mut terms, mut view, mut rpc) = provider_and_tab();
            let mut tab = Terminal::new("tab".into(), "old".into(), Size::default());
            tab.pane.target.generation = 4;
            terms.cache.insert("tab".into(), tab);
            terms.visible.push("tab".into());
            rpc.failure = Some(code);
            terms.shutdown(&mut rpc, &mut view).await;
            terms.forget();
            rpc.failure = None;
            view.surfaces.tabs.clear();
            terms
                .sync(&mut rpc, &mut view, Sync::Reconnect, Some("provider"))
                .await
                .unwrap();
            assert!(rpc.detached.iter().any(|id| id == "tab"));
            assert_eq!(terms.visible, ["provider"]);
            assert!(!terms.cache["provider"].pane.writable());
        }
    }

    /// Catches the next keys answering the agent when a command ends and its tab is hidden.
    #[tokio::test]
    async fn an_ended_command_hidden_by_the_agent_hands_the_keyboard_to_nobody() {
        for lost in [false, true] {
            let (mut terms, mut view, mut rpc) = provider_and_tab();
            let mut tab = Terminal::new("tab".into(), "old".into(), Size::default());
            tab.pane.exit = Some(0);
            terms.cache.insert("tab".into(), tab);
            terms.visible.push("tab".into());
            terms.active = "tab".into();
            rpc.failure = None;
            view.surfaces.tabs.push(v1::Tab {
                id: "plan".into(),
                kind: "document".into(),
                ..Default::default()
            });
            view.surfaces.selected = "plan".into();
            let (sync, before) = if lost {
                terms.forget();
                (Sync::Reconnect, Some("tab"))
            } else {
                (Sync::Update, None)
            };
            terms.sync(&mut rpc, &mut view, sync, before).await.unwrap();
            terms.publish(&mut view);
            assert_eq!((view.active.as_str(), view.panes.len()), ("", 1), "{lost}");
        }
    }

    #[tokio::test]
    async fn changing_focus_cancels_user_writes_and_send_but_keeps_background_replies_ordered() {
        let (mut terms, mut view, mut rpc) = review_fixture();
        let mut tab = Terminal::new("tab".into(), "old".into(), Size::default());
        tab.pane.target.generation = 4;
        terms.cache.insert("tab".into(), tab);
        terms.visible.push("tab".into());
        let provider = grant();
        assert!(terms.write(&rpc, &mut view, &provider, b"running".to_vec()));
        let blocked = rpc.only_call(b"running");
        let queued = send(&mut terms, &mut view, &rpc);
        assert!(terms.write(&rpc, &mut view, &provider, b"stale".to_vec()));
        assert!(terms.enqueue(
            &rpc,
            &mut view,
            provider.clone(),
            Input::Reply(b"first".to_vec())
        ));
        let focus = view.terminal_focus;
        terms.activate(&mut rpc, &mut view, "tab").await.unwrap();
        assert!(queued.await.is_err());
        tokio::task::yield_now().await;
        assert!(blocked.is_closed());
        assert!(!terms.write(&rpc, &mut view, &provider, b"wrong".to_vec()));
        assert!(terms.enqueue(
            &rpc,
            &mut view,
            provider.clone(),
            Input::Reply(b"second".to_vec())
        ));
        terms
            .activate(&mut rpc, &mut view, "provider")
            .await
            .unwrap();
        assert_ne!(view.terminal_focus, focus);
        complete(&mut terms, &mut view, &rpc, b"first").await;
        let second = rpc.only_call(b"second");
        terms.activate(&mut rpc, &mut view, "tab").await.unwrap();
        terms
            .event(
                &mut rpc,
                &mut view,
                &Payload::TerminalControl(v1::TerminalControl {
                    terminal_id: provider.id,
                    lifetime: provider.lifetime,
                    revision: 4,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        tokio::task::yield_now().await;
        assert!(second.is_closed());
        assert!(terms.cache["tab"].pane.writable());
    }

    #[tokio::test]
    async fn wheel_never_takes_control_or_outlives_the_mode_or_grant_behind_a_stalled_write() {
        for change in [
            "none", "reset", "disabled", "observer", "revoked", "hidden", "replaced",
        ] {
            let (mut terms, mut view, mut rpc) = review_fixture();
            let term = terms.cache.get_mut("provider").unwrap();
            let tracking = b"\x1b[?1000h\x1b[?1006h";
            let packet = |offset, reset, data: &[u8]| v1::TerminalOutput {
                terminal_id: grant().id,
                lifetime: grant().lifetime,
                data: data.to_vec(),
                offset,
                reset,
                ..Default::default()
            };
            term.output(&packet(1, false, tracking));
            if change == "observer" {
                term.release();
            }
            let target = term.pane.target.clone();
            let epoch = term.pane.screen.lock().unwrap().mouse_epoch;
            let reports = || {
                [
                    (&b"\x1b[<64;1;1M"[..], false),
                    (b"\x1b[<0;1;1M", false),
                    (b"\x1b[<32;2;1M", true),
                    (b"\x1b[<0;2;1m", false),
                ]
                .map(|(data, motion)| Mouse {
                    epoch,
                    motion,
                    data: data.to_vec(),
                })
            };
            if change != "observer" {
                terms.active = "tab".into();
                assert!(terms.enqueue(&rpc, &mut view, grant(), Input::Reply(vec![1])));
            }
            for report in reports() {
                let scope = Scope {
                    slug: view.chrome.slug.clone(),
                    epoch: view.epoch,
                    selection: view.selection,
                };
                terms
                    .action(
                        &mut rpc,
                        &mut view,
                        scope,
                        Action::Mouse(target.clone(), report),
                    )
                    .await
                    .unwrap();
            }
            assert_eq!(view.notice, None);
            if change == "observer" {
                assert!(terms.writers.is_empty());
                assert!(rpc.writes.lock().unwrap().is_empty());
                continue;
            }
            assert_eq!(terms.active, "tab");
            assert_eq!(terms.writers["provider"].queue.len(), 4);
            let term = terms.cache.get_mut("provider").unwrap();
            match change {
                "reset" | "disabled" => {
                    let reset = change == "reset";
                    term.output(&packet(
                        term.next.unwrap(),
                        reset,
                        if reset { tracking } else { b"\x1b[?1000l" },
                    ));
                    for report in reports() {
                        assert!(!terms.enqueue(&rpc, &mut view, grant(), Input::Mouse(report)));
                    }
                }
                "revoked" => term.pane.target.generation += 1,
                "hidden" => terms.visible.clear(),
                "replaced" => term.pane.target.lifetime = "replacement".into(),
                _ => (),
            }
            complete(&mut terms, &mut view, &rpc, &[1]).await;
            if change == "none" {
                for report in reports() {
                    complete(&mut terms, &mut view, &rpc, &report.data).await;
                }
            }
            assert!(rpc.writes.lock().unwrap().is_empty(), "{change}");
        }
    }

    // Catches hovering that floods the queue, and a press or release lost or reordered by it.
    #[tokio::test]
    async fn mouse_moves_behind_a_stalled_write_collapse_without_displacing_a_press_or_release() {
        let (mut terms, mut view, rpc) = review_fixture();
        let epoch = terms.cache["provider"]
            .pane
            .screen
            .lock()
            .unwrap()
            .mouse_epoch;
        let mut mouse = |terms: &mut Terminals, motion, data: String| {
            let data = data.into_bytes();
            let input = Input::Mouse(Mouse {
                epoch,
                motion,
                data,
            });
            let queued = terms.enqueue(&rpc, &mut view, grant(), input);
            (queued, view.notice.clone())
        };
        mouse(&mut terms, false, "stalled".into());
        mouse(&mut terms, false, "press".into());
        for i in 0..300 {
            assert_eq!(mouse(&mut terms, true, format!("move {i}")), (true, None));
        }
        assert_eq!(terms.writers["provider"].queue.len(), 2);
        mouse(&mut terms, false, "release".into());
        mouse(&mut terms, true, "hover".into());
        mouse(&mut terms, false, "again".into());
        let mut filled = 5;
        while mouse(&mut terms, false, "fill".into()).0 {
            filled += 1;
        }
        assert_eq!(filled, 256);
        assert_eq!(view.notice.take().as_deref(), Some(strings::QUEUE_FULL));
        let crowded = Input::Mouse(Mouse {
            epoch,
            motion: true,
            data: vec![1],
        });
        assert!(!terms.enqueue(&rpc, &mut view, grant(), crowded));
        assert_eq!(view.notice, None);
        for expected in ["stalled", "press", "move 299", "release", "hover", "again"] {
            complete(&mut terms, &mut view, &rpc, expected.as_bytes()).await;
        }
    }

    #[tokio::test]
    async fn observer_burst_shares_one_grant_and_keeps_acknowledging_while_writes_block() {
        let (mut terms, mut view, mut rpc) = review_fixture();
        let term = terms.cache.get_mut("provider").unwrap();
        term.pane.target.generation = 0;
        term.pane.target.revision = 2;
        let source = term.pane.target.clone();
        terms.publish(&mut view);
        let packet = |offset, data| {
            Payload::TerminalOutput(v1::TerminalOutput {
                terminal_id: "provider".into(),
                lifetime: "original".into(),
                offset,
                data,
                ..Default::default()
            })
        };
        terms
            .event(&mut rpc, &mut view, &packet(1, b"\x1b[6n".to_vec()))
            .await
            .unwrap();
        assert!(rpc.writes.lock().unwrap().is_empty());
        rpc.takeover = Some(v1::AcquireControlResponse {
            generation: 3,
            revision: 3,
        });
        let paste = crate::input::paste("two", alacritty_terminal::term::TermMode::BRACKETED_PASTE);
        for bytes in [b"1".to_vec(), paste, vec![13]] {
            let scope = Scope {
                slug: view.chrome.slug.clone(),
                epoch: view.epoch,
                selection: view.selection,
            };
            terms
                .action(
                    &mut rpc,
                    &mut view,
                    scope,
                    Action::Write(source.clone(), bytes),
                )
                .await
                .unwrap();
        }
        assert_eq!(view.current().unwrap().target, grant());
        terms
            .event(&mut rpc, &mut view, &packet(5, vec![b'x'; 65536]))
            .await
            .unwrap();
        assert_eq!(rpc.credits, [65541]);
        for bytes in [b"1".as_slice(), b"\x1b[200~two\x1b[201~", b"\r"] {
            complete(&mut terms, &mut view, &rpc, bytes).await;
        }
        assert!(rpc.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn send_and_clear_wait_for_each_other_in_admission_order_before_later_input() {
        for reverse in [false, true] {
            let (mut terms, mut view, rpc) = review_fixture();
            let clear = &[0x15][..];
            terms.write(&rpc, &mut view, &grant(), b"draft".to_vec());
            if !reverse {
                terms.write(&rpc, &mut view, &grant(), clear.to_vec());
            }
            let mut receipt = send(&mut terms, &mut view, &rpc);
            if reverse {
                terms.write(&rpc, &mut view, &grant(), clear.to_vec());
            }
            terms.write(&rpc, &mut view, &grant(), b"later".to_vec());
            let pair = if reverse {
                [b"Send".as_slice(), clear]
            } else {
                [clear, b"Send"]
            };
            for bytes in [b"draft".as_slice(), pair[0], pair[1], b"later"] {
                complete(&mut terms, &mut view, &rpc, bytes).await;
            }
            assert_eq!(receipt.try_recv().unwrap().unwrap(), None);
            assert!(rpc.writes.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn queued_send_rechecks_the_original_session_document_and_grant_before_dispatch() {
        for change in [
            "slug",
            "selection",
            "tab",
            "hash",
            "source",
            "generation",
            "lifetime",
            "eligibility",
        ] {
            let (mut terms, mut view, rpc) = review_fixture();
            terms.write(&rpc, &mut view, &grant(), vec![1]);
            let mut receipt = send(&mut terms, &mut view, &rpc);
            let doc = std::sync::Arc::make_mut(view.documents.get_mut("review").unwrap());
            match change {
                "slug" => view.chrome.slug = "other".into(),
                "selection" => view.selection += 1,
                "tab" => view.surfaces.selected = "other".into(),
                "hash" => doc.hash = "new".into(),
                "source" => doc.source = "T2.md".into(),
                "generation" => {
                    terms
                        .cache
                        .get_mut("provider")
                        .unwrap()
                        .pane
                        .target
                        .generation += 1
                }
                "lifetime" => {
                    terms
                        .cache
                        .get_mut("provider")
                        .unwrap()
                        .pane
                        .target
                        .lifetime = "new".into()
                }
                _ => doc.text.clear(),
            }
            terms.publish(&mut view);
            complete(&mut terms, &mut view, &rpc, &[1]).await;
            assert!(rpc.writes.lock().unwrap().is_empty(), "{change}");
            if change == "eligibility" {
                assert!(receipt.try_recv().unwrap().is_err());
            } else {
                assert!(
                    matches!(
                        receipt.try_recv(),
                        Err(oneshot::error::TryRecvError::Closed)
                    ),
                    "{change}"
                );
            }
        }
    }

    #[tokio::test]
    async fn full_queues_disconnect_and_ambiguous_failures_resolve_send_without_retry() {
        for disconnect in [true, false] {
            let (mut terms, mut view, rpc) = review_fixture();
            let running = send(&mut terms, &mut view, &rpc);
            let mut queued = send(&mut terms, &mut view, &rpc);
            for _ in 1..256 {
                assert!(terms.write(&rpc, &mut view, &grant(), vec![1]));
            }
            assert!(matches!(
                send(&mut terms, &mut view, &rpc).try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            ));
            assert_eq!(view.notice.as_deref(), Some(strings::QUEUE_FULL));
            let gate = rpc.only_call(b"Send");
            if disconnect {
                terms.forget();
                assert!(running.await.is_err());
            } else {
                gate.send(Err(Status::unavailable("lost"))).unwrap();
                let result = terms.written().await;
                let change = terms.finish_write(&rpc, &mut view, result);
                assert_eq!(change, Change::Structural);
                assert_eq!(
                    running.await.unwrap().unwrap_err().code(),
                    Code::Unavailable
                );
            }
            assert!(matches!(
                queued.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            ));
            assert!(rpc.writes.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn only_ordinary_bytes_can_skip_publishing_readiness_control_reset_notices_and_exit() {
        let (mut terms, mut view, mut rpc) = provider_and_tab();
        let mut out = v1::TerminalOutput {
            terminal_id: "provider".into(),
            lifetime: "original".into(),
            ..Default::default()
        };
        let mut send = async |terms: &mut Terminals, view: &mut View, payload: Payload| {
            terms.event(&mut rpc, view, &payload).await.unwrap()
        };
        let packet = |out: &v1::TerminalOutput| Payload::TerminalOutput(out.clone());
        assert_eq!(
            send(&mut terms, &mut view, packet(&out)).await,
            Change::Ignored
        );
        out.replay = true;
        assert_eq!(
            send(&mut terms, &mut view, packet(&out)).await,
            Change::Structural
        );
        out.replay = false;
        out.data = vec![b'x'];
        assert_eq!(
            send(&mut terms, &mut view, packet(&out)).await,
            Change::Structural
        );
        assert!(terms.cache["provider"].pane.ready());
        let control = Payload::TerminalControl(v1::TerminalControl {
            terminal_id: out.terminal_id.clone(),
            lifetime: out.lifetime.clone(),
            generation: 3,
            revision: 3,
            ..Default::default()
        });
        assert_eq!(
            send(&mut terms, &mut view, control).await,
            Change::Structural
        );
        out.reset = true;
        assert_eq!(
            send(&mut terms, &mut view, packet(&out)).await,
            Change::Structural
        );
        out.reset = false;
        out.offset = 1;
        out.data = b"\x1b[6n".to_vec();
        assert_eq!(
            send(&mut terms, &mut view, packet(&out)).await,
            Change::Screen
        );
        assert!(
            matches!(&terms.writers["provider"].queue.back().unwrap().1, Input::Reply(data) if data == b"\x1b[1;2R")
        );
        terms
            .writers
            .get_mut("provider")
            .unwrap()
            .queue
            .resize_with(256, || (grant(), Input::Bytes(vec![])));
        out.offset += out.data.len() as u64;
        assert_eq!(
            send(&mut terms, &mut view, packet(&out)).await,
            Change::Structural
        );
        assert_eq!(view.notice.as_deref(), Some(strings::QUEUE_FULL));
        out.offset += out.data.len() as u64;
        out.data.clear();
        out.exit_code = Some(42);
        assert_eq!(
            send(&mut terms, &mut view, packet(&out)).await,
            Change::Structural
        );
        assert_eq!(terms.cache["provider"].pane.exit, Some(42));
        assert!(terms.writers.is_empty());
        assert_eq!(view.notice.as_deref(), Some(strings::CANCELLED));
    }

    #[tokio::test]
    async fn a_vanished_tab_cannot_steal_the_provider_grant_or_cancel_queued_input() {
        for selected in [None, Some("tab")] {
            let (mut terms, mut view, mut rpc) = provider_and_tab();
            let original = terms.cache["provider"].pane.target.clone();
            terms
                .sync(&mut rpc, &mut view, Sync::Update, selected)
                .await
                .unwrap();
            terms.publish(&mut view);
            assert_eq!(view.panes.len(), 1);
            assert_eq!(view.current().unwrap().target, original);
            assert!(!terms.cache.contains_key("tab"));
            terms.write(&rpc, &mut view, &original, b"second".to_vec());
            assert!(
                matches!(terms.writers.get_mut("provider").unwrap().queue.make_contiguous(), [(_, Input::Bytes(first)), (_, Input::Bytes(second))] if first == b"first" && second == b"second")
            );
            assert!(view.notice.is_none());
            rpc.tab = "replacement".into();
            rpc.failure = None;
            terms
                .sync(&mut rpc, &mut view, Sync::Update, None)
                .await
                .unwrap();
            terms.publish(&mut view);
            assert_eq!(view.panes[1].target.lifetime, "replacement");
            assert_eq!(view.current().unwrap().target, original);
        }
    }

    #[tokio::test]
    async fn gap_recovery_for_a_vanished_active_tab_cancels_only_its_writer() {
        let (mut terms, mut view, mut rpc) = provider_and_tab();
        let mut tab = Terminal::new("tab".into(), "old".into(), Size::default());
        tab.output(&v1::TerminalOutput {
            terminal_id: "tab".into(),
            lifetime: "old".into(),
            replay: true,
            ..Default::default()
        });
        tab.pane.target.generation = 4;
        terms.cache.insert("tab".into(), tab);
        terms.visible.push("tab".into());
        terms.active = "tab".into();
        let gap = Payload::TerminalOutput(v1::TerminalOutput {
            terminal_id: "tab".into(),
            lifetime: "old".into(),
            offset: 10,
            ..Default::default()
        });
        assert_eq!(
            terms.event(&mut rpc, &mut view, &gap).await.unwrap(),
            Change::Structural
        );
        terms.publish(&mut view);
        assert!(view.active.is_empty());
        assert_eq!(view.panes.len(), 1);
        assert_eq!(view.panes[0].target.id, "provider");
        assert!(!terms.writers.contains_key("tab"));
        assert_eq!(terms.writers["provider"].queue.len(), 1);
        assert!(!terms.cache.contains_key("tab"));
    }

    #[tokio::test]
    async fn attachment_failures_other_than_a_missing_tab_reach_connection_handling() {
        for code in [Code::FailedPrecondition, Code::Unavailable, Code::NotFound] {
            let (mut terms, mut view, mut rpc) = provider_and_tab();
            if code == Code::NotFound {
                terms.visible.clear();
            }
            rpc.failure = Some(code);
            let error = terms
                .sync(&mut rpc, &mut view, Sync::Update, None)
                .await
                .unwrap_err();
            assert_eq!(error.code(), code);
        }
    }

    #[tokio::test]
    async fn a_tab_closed_after_attach_but_before_acquire_keeps_the_old_grant() {
        for code in [Code::NotFound, Code::FailedPrecondition] {
            let (mut terms, mut view, mut rpc) = provider_and_tab();
            let original = terms.cache["provider"].pane.target.clone();
            rpc.failure = None;
            rpc.acquire_failure = Some(code);
            terms
                .sync(&mut rpc, &mut view, Sync::Update, Some("tab"))
                .await
                .unwrap();
            terms.publish(&mut view);
            assert!(
                view.notice
                    .as_deref()
                    .is_some_and(|s| s.contains("acquire failed"))
            );
            assert_eq!(view.current().unwrap().target, original);
            assert_eq!(terms.writers["provider"].queue.len(), 1);
            if code == Code::NotFound {
                assert_eq!(view.panes.len(), 1);
            }
        }
    }
}

impl View {
    pub fn conversation(&self) -> Option<&Target> {
        self.send_target().ok()
    }

    pub(crate) fn send_target(&self) -> Result<&Target, &'static str> {
        self.panes
            .iter()
            .find(|p| {
                p.target.id == self.chrome.terminal && !p.target.lifetime.is_empty() && p.ready()
            })
            .map(|p| &p.target)
            .ok_or("The agent isn’t running")
    }
}
