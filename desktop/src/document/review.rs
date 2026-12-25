use super::*;
use crate::{
    answers::{Answers, Notice},
    artifacts::{Answer, Artifact, Item, Kind},
    field::{Editor, Field},
    session::Review,
    terminal::Target,
};
use gpui::ClipboardItem;

#[derive(Default)]
pub(super) struct Reading {
    pub plain: bool,
    automatic: bool,
    pub advance: Option<String>,
    pub index: usize,
    pub all: bool,
    pub follow: bool,
    pub list: bool,
    pub collapsed: bool,
}

impl Reading {
    pub fn first(a: &Artifact) -> Self {
        let next = a.items.iter().position(|i| !i.answered());
        Self {
            index: next.unwrap_or_default(),
            list: a.kind == Some(Kind::Audit),
            collapsed: a.kind == Some(Kind::Research)
                || a.kind == Some(Kind::Todo) && next.is_none(),
            ..Default::default()
        }
    }
    pub fn reveal(&mut self, a: &Artifact, line: usize) {
        self.advance = None;
        if self.plain && !self.automatic {
            return;
        }
        self.plain = false;
        self.automatic = false;
        if a.kind == Some(Kind::Plan) || a.kind == Some(Kind::Research) {
            if let Some(i) = a.sections.iter().position(|s| s.lines.contains(&line)) {
                self.index = i;
                self.collapsed = false;
                self.follow = false;
            } else if a.kind == Some(Kind::Plan) {
                self.index = 0;
            }
        } else if let Some(i) = a.items.iter().rposition(|item| item.lines.contains(&line)) {
            self.index = i;
            self.list = false;
            self.collapsed = false;
        } else if a.kind.is_some() && a.kind != Some(Kind::Todo) {
            self.plain = true;
            self.automatic = true;
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum Op {
    Plain(bool),
    At(usize),
    All,
    Follow,
    List,
    Pick(String),
    Note,
    Save,
    CopyDraft(String),
    CopyTask(usize, String),
    Discard(String),
    Reapply(String),
    Send(Option<Target>),
    Zoom(usize, i32),
    Full(usize),
    Source(usize),
}

type Key = (String, String);

impl Reader {
    pub(super) fn structured(&self) -> Option<Kind> {
        let a = &self.source.artifact;
        if self.review.plain {
            return None;
        }
        match a.kind? {
            Kind::Spec if a.items.is_empty() => None,
            Kind::Plan | Kind::Research if a.sections.is_empty() => None,
            kind => Some(kind),
        }
    }
    pub(super) fn item(&self) -> Option<&Item> {
        self.source.artifact.items.get(self.review.index)
    }
    pub(super) fn progress(&self) -> usize {
        let sections = &self.source.artifact.sections;
        sections
            .iter()
            .position(|s| s.phase.is_some() && (s.met < s.total || s.total == 0))
            .or_else(|| sections.iter().rposition(|s| s.phase.is_some()))
            .unwrap_or(0)
    }
    fn turn(&mut self, index: usize) {
        let a = &self.source.artifact;
        self.review.advance = None;
        self.review.list = false;
        self.review.follow = false;
        self.review.collapsed = self.structured() == Some(Kind::Research)
            && self.review.index == index
            && !self.review.collapsed;
        self.review.index = index;
        self.review.all = false;
        let line = match a.kind {
            Some(Kind::Research | Kind::Plan) => a.sections.get(index).map(|s| s.lines.start),
            _ => self.item().map(|i| i.lines.start),
        }
        .unwrap_or_default();
        self.scroll.remeasure();
        self.reveal(line);
    }
    pub(super) fn after_save(&mut self) {
        let kind = self.structured();
        if self.review.list
            || self.review.advance.take().is_none_or(|key| {
                self.item()
                    .is_none_or(|item| item.key != key || !item.answered())
            })
        {
            return;
        }
        let items = &self.source.artifact.items;
        let next = (self.review.index + 1..items.len())
            .chain(0..=self.review.index.min(items.len().saturating_sub(1)))
            .find(|&n| items.get(n).is_some_and(|item| !item.answered()));
        if let Some(next) = next {
            self.turn(next);
        } else if kind != Some(Kind::Spec) {
            self.review.list = kind == Some(Kind::Audit);
            self.review.collapsed = kind == Some(Kind::Todo);
            self.scroll.remeasure();
            self.reveal(0);
        }
    }
}

impl Workbench {
    fn answer_key(&self, doc: &Document) -> Key {
        (self.view.chrome.slug.clone(), doc.source.clone())
    }
    pub(crate) fn edits(&self, doc: &Document) -> Option<&Answers> {
        self.answers.get(&self.answer_key(doc))
    }
    pub(super) fn local(&self, doc: &Document, item: &Item) -> Answer {
        self.edits(doc)
            .and_then(|e| e.drafts.get(&item.key))
            .filter(|d| d.current(&self.view.instance, doc))
            .map_or_else(|| item.saved.clone(), |d| d.answer.clone())
    }
    pub(crate) fn note_changed(&mut self) {
        let Editor::Note {
            field,
            document,
            key,
            ..
        } = &self.editor
        else {
            return;
        };
        if field.composing() {
            return;
        }
        self.workspace.cancel_advance();
        let Some(r) = self.workspace.readers.get(document) else {
            return;
        };
        let d = &r.source.doc;
        let Some(item) = r.source.artifact.item(key) else {
            return;
        };
        let mut answer = self
            .edits(d)
            .and_then(|e| e.drafts.get(key))
            .map_or_else(|| item.saved.clone(), |d| d.answer.clone());
        answer.note = field.text().to_owned();
        self.answers.entry(self.answer_key(d)).or_default().edit(
            &self.view.instance,
            d,
            item,
            answer,
        );
    }
    pub(super) fn send_status(&self, reader: &Reader) -> Result<&Target, &'static str> {
        let doc = &reader.source.doc;
        let a = &reader.source.artifact;
        let edits = self.edits(doc);
        if let Some(edits) = edits
            && (edits.pending() || !edits.drafts.is_empty())
        {
            return Err(edits.message.unwrap_or(if edits.retryable() {
                crate::answers::SAVE_FAILED
            } else {
                "Not saved"
            }));
        }
        if !a.can_send() {
            return Err(match a.kind {
                Some(Kind::Audit) => "Nothing accepted yet",
                Some(Kind::Spec) => "No answers yet",
                _ => "Nothing new to tell it",
            });
        }
        let target = self.view.send_target()?;
        if edits.is_some_and(|e| e.unchanged(&self.view.instance, &target.lifetime, doc, a)) {
            return Err(if a.kind == Some(Kind::Todo) {
                "Nothing new to tell it"
            } else {
                "Sent"
            });
        }
        Ok(target)
    }

    pub(crate) fn blur_note(&mut self, cx: &mut Context<Self>) {
        let Editor::Note { document, key, .. } = &self.editor else {
            return;
        };
        let Some(reader) = self.workspace.readers.get(document) else {
            return;
        };
        let d = &reader.source.doc;
        let scope = self.answer_key(d);
        let Some(edits) = self.answers.get_mut(&scope) else {
            return;
        };
        if !edits.drafts.contains_key(key) {
            return;
        }
        edits.commit(key);
        self.flush(&document.clone(), cx);
    }

    fn flush(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(r) = self.workspace.readers.get(id) else {
            return;
        };
        let d = &r.source.doc;
        let key = self.answer_key(d);
        let Some(edits) = self.answers.get_mut(&key) else {
            return;
        };
        if self.view.selected_tab() != Some(id)
            || !matches!(self.view.status, crate::session::State::Connected)
            || self.switching.is_some()
        {
            if !edits.drafts.is_empty() && !edits.pending() {
                edits.failed();
            }
            return;
        }
        if let Some(text) = edits.begin(
            &self.view.instance,
            d,
            &r.source.artifact,
            self.view
                .completed_saves
                .get(id)
                .copied()
                .unwrap_or_default(),
        ) {
            self.submit(id, Review::Save(text), cx);
        }
    }

    pub(crate) fn sync_answers(&mut self, cx: &mut Context<Self>) {
        for r in self.workspace.readers.values() {
            if r.source.artifact.kind == Some(Kind::Todo) {
                self.answers
                    .entry(self.answer_key(&r.source.doc))
                    .or_default()
                    .initial_tasks(&r.source.artifact);
            }
        }
        let pending: Vec<_> = self
            .answers
            .iter()
            .filter(|(_, e)| e.pending())
            .map(|(k, _)| k.clone())
            .collect();
        for key in pending {
            self.settle(&key, cx);
        }
    }

    fn settle(&mut self, key: &Key, cx: &mut Context<Self>) {
        let current = self.view.documents.iter().find(|(_, d)| {
            self.view.chrome.slug == key.0
                && d.source == key.1
                && matches!(self.view.status, crate::session::State::Connected)
        });
        let edits = self.answers.get_mut(key).unwrap();
        let completed = current
            .and_then(|(id, _)| self.view.completed_saves.get(id))
            .copied()
            .unwrap_or_default();
        let saved = edits.reconcile(&self.view.instance, current.map(|(_, d)| d), completed);
        if !saved {
            return;
        }
        let id = current.unwrap().0.clone();
        if !edits.drafts.is_empty() {
            self.flush(&id, cx);
        } else if self.view.selected_tab() == Some(&id)
            && !self.searching()
            && self.switching.is_none()
            && let Some(reader) = self.workspace.readers.get_mut(&id)
        {
            reader.after_save();
        }
    }

    pub(crate) fn review_enabled(&self, id: &str, hash: &str, op: &Op) -> bool {
        let Some(r) = self.workspace.readers.get(id) else {
            return false;
        };
        let d = &r.source.doc;
        if self.view.selected_tab() != Some(id) || d.hash != hash {
            return false;
        }
        let e = self.edits(d);
        let pending = e.is_some_and(Answers::pending);
        let conflict = e
            .and_then(|e| e.conflicts(&self.view.instance, d, &r.source.artifact))
            .is_some();
        let dirty = e.is_some_and(|e| !e.drafts.is_empty());
        match op {
            Op::Save => {
                matches!(self.view.status, crate::session::State::Connected)
                    && dirty
                    && !pending
                    && !conflict
            }
            Op::Send(target) => self
                .send_status(r)
                .is_ok_and(|ready| Some(ready) == target.as_ref()),
            Op::Note | Op::Pick(_) => {
                !conflict && r.item().is_some() && !r.review.list && !r.review.plain
            }
            Op::Discard(key) | Op::CopyDraft(key) | Op::Reapply(key) => {
                !pending
                    && e.and_then(|e| e.conflicts(&self.view.instance, d, &r.source.artifact))
                        .is_some_and(|(current, draft)| {
                            current == key
                                && (!matches!(op, Op::Reapply(_))
                                    || r.source
                                        .artifact
                                        .item(key)
                                        .is_some_and(|item| draft.compatible(item)))
                        })
            }
            Op::At(i) => {
                *i < r
                    .source
                    .artifact
                    .items
                    .len()
                    .max(r.source.artifact.sections.len())
            }
            _ => true,
        }
    }
    pub(crate) fn review_action(&mut self, id: String, op: Op, cx: &mut Context<Self>) {
        let r = &self.workspace.readers[&id];
        let source = r.source.clone();
        let d = &source.doc;
        let key = self.answer_key(d);
        let index = r.review.index;
        let following = r.progress();
        if let Op::CopyTask(line, text) = op {
            self.copy_with_feedback(text, Copied::Task(id, line), cx);
            return;
        }
        if let Op::CopyDraft(ref k) = op {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.answers[&key].drafts[k].copy(),
            ));
            return;
        }
        if let Op::Send(Some(target)) = op {
            self.confirm_action(
                crate::tabs::Decision::Send {
                    id,
                    source: d.source.clone(),
                    hash: d.hash.clone(),
                    target,
                },
                cx,
            );
            return;
        }
        if !matches!(op, Op::Pick(_)) {
            self.dismiss(cx);
        }
        if !matches!(op, Op::Save) {
            self.workspace.readers.get_mut(&id).unwrap().review.advance = None;
        }
        self.workspace.focus(id.clone());
        match op {
            Op::Pick(_) | Op::Note => {
                let Some(item) = source.artifact.items.get(index) else {
                    return;
                };
                let mut value = self.local(d, item);
                if let Op::Pick(choice) = op {
                    if !item.accepts(&choice) {
                        return;
                    }
                    value.choice =
                        if choice == value.choice && source.artifact.kind != Some(Kind::Todo) {
                            String::new()
                        } else {
                            choice
                        };
                    if !value.choice.is_empty() && value.choice != "open" {
                        self.workspace.readers.get_mut(&id).unwrap().review.advance =
                            Some(item.key.clone());
                    }
                    let edits = self.answers.entry(key).or_default();
                    edits.edit(&self.view.instance, d, item, value);
                    edits.commit(&item.key);
                    self.dismiss(cx);
                    self.flush(&id, cx);
                } else {
                    self.transition(
                        Editor::Note {
                            document: id,
                            key: item.key.clone(),
                            field: Field::note(value.note),
                        },
                        cx,
                    );
                }
            }
            Op::CopyDraft(_) | Op::Send(_) => (),
            Op::Discard(k) => {
                let edits = self.answers.get_mut(&key).unwrap();
                edits.drafts.remove(&k);
                edits.message = None;
                self.flush(&id, cx);
            }
            Op::Reapply(k) => {
                if let Some((i, item)) = source
                    .artifact
                    .items
                    .iter()
                    .enumerate()
                    .find(|(_, item)| item.key == k)
                {
                    self.answers
                        .entry(key)
                        .or_default()
                        .reapply(&self.view.instance, d, item);
                    self.workspace.readers.get_mut(&id).unwrap().turn(i);
                    self.flush(&id, cx);
                }
            }
            Op::Save => {
                self.answers.get_mut(&key).unwrap().retry();
                self.flush(&id, cx);
            }
            op => {
                let r = self.workspace.readers.get_mut(&id).unwrap();
                match op {
                    Op::At(i) => r.turn(i),
                    Op::All => {
                        r.review.all = !r.review.all;
                        r.review.collapsed = true;
                        r.reveal(0);
                    }
                    Op::Follow => {
                        let track = !r.review.follow;
                        if track {
                            r.turn(following);
                        }
                        r.review.follow = track;
                    }
                    Op::List => {
                        r.review.list = !r.review.list;
                        r.reveal(0);
                    }
                    Op::Plain(plain) => {
                        if r.review.plain == plain {
                            return;
                        }
                        r.review.plain = plain;
                        r.review.automatic = false;
                        r.reveal(0);
                    }
                    _ => r.diagram_action(op),
                }
                r.scroll.remeasure();
            }
        }
    }
    pub(crate) fn submit(&mut self, id: &str, review: Review, cx: &mut Context<Self>) {
        let d = &self.view.documents[id];
        let key = self.answer_key(d);
        let edits = self.answers.entry(key.clone()).or_default();
        let notice = match &review {
            Review::Send(target) => {
                edits.sending = true;
                edits.message = Some("Sending…");
                Some((
                    target.lifetime.clone(),
                    Notice::new(d, &self.workspace.readers[id].source.artifact),
                ))
            }
            Review::Save(_) => None,
        };
        let receive = self.commands.review(&self.view, id, review);
        let instance = self.view.instance.clone();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let result = receive.await;
            let _ = this.update(cx, |this, cx| {
                let edits = this.answers.get_mut(&key).unwrap();
                if let Some((lifetime, notice)) = notice {
                    edits.sending = false;
                    if matches!(result, Ok(Ok(None))) {
                        edits.sent(instance.clone(), lifetime, notice);
                        edits.message = None;
                    } else {
                        edits.message = Some("Send unconfirmed. Check the conversation.");
                    }
                    if this.view.chrome.slug == key.0
                        && this.view.instance == instance
                        && this
                            .view
                            .documents
                            .get(&id)
                            .is_some_and(|d| d.source == key.1)
                    {
                        this.flush(&id, cx);
                    }
                } else if let Ok(Ok(Some(hash))) = result {
                    edits.acknowledge(hash);
                    this.settle(&key, cx);
                } else {
                    edits.failed();
                }
                cx.notify();
            });
        })
        .detach();
    }
}
