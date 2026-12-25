use super::*;
use crate::{
    answers::{Answers, Notice},
    artifacts::{Answer, Artifact, Item, Kind},
    field::{Editor, Field},
    session::Review,
    terminal::Target,
};
use gpui::{ClipboardItem, Window};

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
        let index = a
            .items
            .iter()
            .position(|i| {
                if a.kind == Some(Kind::Todo) {
                    i.saved.choice == "open"
                } else {
                    !i.answered()
                }
            })
            .unwrap_or_default();
        Self {
            index,
            collapsed: a.kind == Some(Kind::Research),
            ..Default::default()
        }
    }
    pub fn reveal(&mut self, a: &Artifact, line: usize) {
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
        } else if a.kind.is_some() && a.kind != Some(Kind::Todo) {
            self.plain = true;
            self.automatic = true;
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum Op {
    Plain,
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
            Kind::Spec | Kind::Todo if a.items.is_empty() => None,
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
        if self.structured() != Some(Kind::Audit) {
            return;
        }
        let items = &self.source.artifact.items;
        let next = (self.review.index + 1..items.len())
            .chain(0..=self.review.index.min(items.len().saturating_sub(1)))
            .find(|&n| items.get(n).is_some_and(|item| !item.answered()));
        if let Some(next) = next {
            self.turn(next);
        } else {
            self.review.list = true;
            self.scroll.remeasure();
            self.reveal(0);
        }
    }
}

impl Workbench {
    fn answer_key(&self, doc: &Document) -> Key {
        (self.view.chrome.slug.clone(), doc.source.clone())
    }
    pub(super) fn edits(&self, doc: &Document) -> Option<&Answers> {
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
    pub(crate) fn review_enabled(&self, id: &str, hash: &str, op: &Op) -> bool {
        let Some(r) = self.workspace.readers.get(id) else {
            return false;
        };
        let d = &r.source.doc;
        if self.view.selected_tab() != Some(id) || d.hash != hash {
            return false;
        }
        let e = self.edits(d);
        let pending = e.is_some_and(|e| e.pending);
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
            Op::Send(None) => false,
            Op::Send(Some(target)) => {
                matches!(self.view.status, crate::session::State::Connected)
                    && self.view.conversation() == Some(target)
                    && !dirty
                    && !pending
                    && r.source.artifact.can_send()
                    && e.is_none_or(|e| !e.notified(&self.view.instance, &target.lifetime, hash))
            }
            Op::Note | Op::Pick(_) => !conflict && r.item().is_some(),
            Op::Discard(key) | Op::CopyDraft(key) | Op::Reapply(key) => {
                !pending && e.is_some_and(|e| e.drafts.contains_key(key))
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
    pub(crate) fn review_action(
        &mut self,
        id: String,
        op: Op,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            self.answers.entry(key.clone()).or_default().pending = true;
            let receive = window.prompt(
                gpui::PromptLevel::Warning,
                "Send and press Enter?",
                Some(if target.generation == 0 {
                    "This takes control of the provider terminal. Clear any terminal draft first."
                } else {
                    "Clear any terminal draft first."
                }),
                &["Cancel", "Send"],
                cx,
            );
            let epoch = self.view.epoch;
            let selection = self.view.selection;
            cx.spawn(async move |this, cx| {
                let confirmed = receive.await == Ok(1);
                let _ = this.update(cx, |this, cx| {
                    this.answers.entry(key.clone()).or_default().pending = false;
                    cx.notify();
                    if confirmed
                        && this.view.chrome.slug == key.0
                        && this.view.epoch == epoch
                        && this.view.selection == selection
                        && this
                            .view
                            .documents
                            .get(&id)
                            .is_some_and(|doc| doc.source == source.doc.source)
                        && this.review_enabled(
                            &id,
                            &source.doc.hash,
                            &Op::Send(Some(target.clone())),
                        )
                    {
                        this.submit(&id, Review::Send(target), cx)
                    }
                });
            })
            .detach();
            return;
        }
        self.dismiss(cx);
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
                    self.answers
                        .entry(key)
                        .or_default()
                        .edit(&self.view.instance, d, item, value);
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
                self.answers.entry(key).or_default().drafts.remove(&k);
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
                }
            }
            Op::Save => {
                if let Some(text) =
                    self.answers[&key].prepare(&self.view.instance, d, &source.artifact)
                {
                    self.submit(&id, Review::Save(text), cx);
                } else {
                    self.answers.entry(key).or_default().message =
                        Some("Check note headings and code fences.");
                }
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
                    Op::Plain => {
                        r.review.plain = !r.review.plain;
                        r.review.automatic = false;
                        r.reveal(0);
                    }
                    _ => r.diagram_action(op),
                }
                r.scroll.remeasure();
            }
        }
    }
    fn submit(&mut self, id: &str, review: Review, cx: &mut Context<Self>) {
        let d = &self.view.documents[id];
        let key = self.answer_key(d);
        let edits = self.answers.entry(key.clone()).or_default();
        let submitted = edits.drafts.clone();
        edits.pending = true;
        let lifetime = match &review {
            Review::Send(target) => Some(target.lifetime.clone()),
            Review::Save(_) => None,
        };
        let saving = lifetime.is_none();
        let initial = self.workspace.readers[id]
            .item()
            .map(|item| item.key.clone());
        edits.message = Some(if saving { "Saving…" } else { "Sending…" });
        let receive = self.commands.review(&self.view, id, review);
        let instance = self.view.instance.clone();
        let base = d.hash.clone();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let result = receive.await;
            let _ = this.update(cx, |this, cx| {
                let edits = this.answers.entry(key.clone()).or_default();
                edits.pending = false;
                match result {
                    Ok(Ok(Some(hash))) => {
                        edits.saved(&instance, &base, &hash, &submitted);
                        if edits.drafts.is_empty()
                            && this.view.selected_tab() == Some(&id)
                            && !this.searching()
                            && this.view.instance == instance
                            && this.view.chrome.slug == key.0
                            && let Some(reader) = this.workspace.readers.get_mut(&id)
                            && reader.structured() == Some(Kind::Audit)
                            && !reader.review.list
                            && reader.item().map(|item| &item.key) == initial.as_ref()
                        {
                            if reader.source.doc.hash == hash {
                                reader.after_save();
                            } else if reader.source.doc.hash == base {
                                reader.review.advance = Some(hash);
                            }
                        }
                    }
                    Ok(Ok(None)) => {
                        edits.sent = lifetime.map(|lifetime| Notice {
                            instance,
                            lifetime,
                            hash: base,
                        });
                        edits.message = None;
                    }
                    _ if saving => edits.message = Some(crate::answers::SAVE_FAILED),
                    _ => edits.message = Some("Send unconfirmed. Check the conversation."),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
