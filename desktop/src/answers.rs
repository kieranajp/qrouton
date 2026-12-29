use crate::{
    artifacts::{Answer, Artifact, Item, Kind},
    field::Editor,
    session::{Review, State},
    window::Workbench,
};
use gpui::{App, Context};
use qrouton_rpc::v1::Document;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

/// A session's slug and a document's source.
type Key = (String, String);
/// The reader draws from a shared copy, so write only when something changes.
pub(crate) type Sheets = HashMap<Key, Arc<Answers>>;

#[derive(Clone, Debug)]
pub struct Draft {
    pub title: String,
    pub answer: Answer,
    hash: String,
    instance: String,
    option: Option<String>,
    queued: Option<Answer>,
    failed: bool,
}

impl Draft {
    pub fn current(&self, instance: &str, doc: &Document) -> bool {
        self.hash == doc.hash && self.instance == instance
    }
    pub fn compatible(&self, item: &Item) -> bool {
        let choice = &self.answer.choice;
        (!item.is_question() || self.title == item.title)
            && (choice.is_empty() || item.accepts(choice))
            && self.option.as_deref() == item.option(choice)
    }
    pub fn copy(&self) -> String {
        [self.answer.choice.as_str(), self.answer.note.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub(crate) const SAVE_FAILED: &str = "Couldn’t save this";
pub(crate) const INVALID: &str = "Check note headings and code fences.";

type Drafts = BTreeMap<String, Draft>;
type Tasks = BTreeMap<String, Answer>;

fn tasks(a: &Artifact) -> Tasks {
    a.items
        .iter()
        .map(|item| (item.key.clone(), item.saved.clone()))
        .collect()
}

#[derive(Clone, Default)]
pub struct Answers {
    pub drafts: Drafts,
    pub(crate) message: Option<&'static str>,
    saving: Option<Save>,
    pub(crate) sending: bool,
    initial: Option<Tasks>,
    sent: BTreeMap<(String, String), Notice>,
}

#[derive(Clone)]
struct Save {
    instance: String,
    base: Arc<Document>,
    completed: u64,
    submitted: BTreeMap<String, Answer>,
    text: String,
    ack: Option<String>,
}

#[derive(Clone)]
pub(crate) enum Notice {
    Todo(Tasks),
    Document(String),
}

impl Notice {
    pub fn new(doc: &Document, a: &Artifact) -> Self {
        if a.kind == Some(Kind::Todo) {
            Self::Todo(tasks(a))
        } else {
            Self::Document(doc.hash.clone())
        }
    }
}

#[cfg(test)]
impl Answers {
    /// With one answer that nobody has saved.
    pub(crate) fn unsaved() -> Self {
        let draft = Draft {
            title: String::new(),
            answer: Answer::default(),
            hash: String::new(),
            instance: String::new(),
            option: None,
            queued: None,
            failed: true,
        };
        Self {
            drafts: [("Q1".into(), draft)].into(),
            ..Default::default()
        }
    }
}

impl Answers {
    pub(crate) fn initial_tasks(&mut self, a: &Artifact) {
        self.initial.get_or_insert_with(|| tasks(a));
    }

    pub(crate) fn sent(&mut self, instance: String, lifetime: String, notice: Notice) {
        self.sent.insert((instance, lifetime), notice);
    }

    pub(crate) fn unchanged(
        &self,
        instance: &str,
        lifetime: &str,
        doc: &Document,
        a: &Artifact,
    ) -> bool {
        match self.sent.get(&(instance.into(), lifetime.into())) {
            Some(Notice::Document(sent)) => sent == &doc.hash,
            sent if a.kind == Some(Kind::Todo) => {
                let base = match sent {
                    Some(Notice::Todo(saved)) => Some(saved),
                    _ => self.initial.as_ref(),
                };
                base.is_none_or(|saved| {
                    saved.len() == a.items.len()
                        && a.items.iter().all(|i| saved.get(&i.key) == Some(&i.saved))
                })
            }
            _ => false,
        }
    }

    pub(crate) fn pending(&self) -> bool {
        self.saving.is_some() || self.sending
    }

    pub fn edit(&mut self, instance: &str, doc: &Document, item: &Item, value: Answer) {
        if !self.pending() {
            self.message = None;
        }
        if self.saving.is_none() && value == item.saved {
            self.drafts.remove(&item.key);
            return;
        }
        let draft = self
            .drafts
            .entry(item.key.clone())
            .or_insert_with(|| Draft {
                title: item.title.clone(),
                answer: Default::default(),
                hash: doc.hash.clone(),
                instance: instance.into(),
                option: None,
                queued: None,
                failed: false,
            });
        draft.option = item.option(&value.choice).map(str::to_owned);
        draft.answer = value;
    }

    pub fn commit(&mut self, key: &str) {
        if let Some(draft) = self.drafts.get_mut(key) {
            draft.queued = Some(draft.answer.clone());
        }
    }

    pub fn conflicts(
        &self,
        instance: &str,
        doc: &Document,
        artifact: &Artifact,
    ) -> Option<(&String, &Draft)> {
        self.drafts
            .iter()
            .find(|(key, d)| !d.current(instance, doc) || artifact.item(key).is_none())
    }

    pub fn reapply(&mut self, instance: &str, doc: &Document, item: &Item) {
        if let Some(draft) = self.drafts.get(&item.key)
            && draft.compatible(item)
        {
            let value = draft.answer.clone();
            self.drafts.remove(&item.key);
            self.edit(instance, doc, item, value);
            self.commit(&item.key);
        }
    }

    pub fn prepare(&self, instance: &str, doc: &Document, artifact: &Artifact) -> Option<String> {
        if self.pending()
            || self.drafts.is_empty()
            || self.conflicts(instance, doc, artifact).is_some()
        {
            return None;
        }
        let drafts = self
            .drafts
            .iter()
            .map(|(key, d)| (key.clone(), d.answer.clone()))
            .collect();
        Self::replace(doc, artifact, &drafts)
    }

    fn replace(
        doc: &Document,
        artifact: &Artifact,
        drafts: &BTreeMap<String, Answer>,
    ) -> Option<String> {
        let mut text = doc.text.clone();
        let mut changes = drafts
            .iter()
            .map(|(key, draft)| Some((artifact.item(key)?, draft)))
            .collect::<Option<Vec<_>>>()?;
        changes.sort_by_key(|(item, _)| std::cmp::Reverse(item.lines.start));
        for (item, value) in changes {
            text = item.replace(&text, value)?;
        }
        let checked = Artifact::parse(&Document {
            text: text.clone(),
            ..doc.clone()
        });
        if !artifact
            .sections
            .iter()
            .map(|s| &s.title)
            .eq(checked.sections.iter().map(|s| &s.title))
            || checked.items.len() != artifact.items.len()
        {
            return None;
        }
        for (before, after) in artifact.items.iter().zip(&checked.items) {
            let expected = drafts.get(&before.key).unwrap_or(&before.saved);
            let note = if artifact.kind == Some(Kind::Todo) && drafts.contains_key(&before.key) {
                crate::artifacts::task_note(&expected.note)
            } else {
                expected.note.trim().replace("\r\n", "\n")
            };
            if before.key != after.key
                || before.title != after.title
                || after.saved.choice != expected.choice
                || after.saved.note != note
            {
                return None;
            }
        }
        Some(text)
    }

    pub fn begin(
        &mut self,
        instance: &str,
        doc: &Arc<Document>,
        a: &Artifact,
        completed: u64,
    ) -> Option<String> {
        if self.pending() || self.conflicts(instance, doc, a).is_some() {
            return None;
        }
        let submitted: BTreeMap<_, _> = self
            .drafts
            .iter_mut()
            .filter_map(|(k, d)| Some((k.clone(), d.queued.take()?)))
            .collect();
        if submitted.is_empty() {
            return None;
        }
        let Some(text) = Self::replace(doc, a, &submitted) else {
            self.message = Some(INVALID);
            return None;
        };
        if text == doc.text {
            self.drafts
                .retain(|key, draft| submitted.get(key) != Some(&draft.answer));
            self.message = None;
            return None;
        }
        self.saving = Some(Save {
            instance: instance.into(),
            base: doc.clone(),
            completed,
            submitted,
            text: text.clone(),
            ack: None,
        });
        self.message = Some("Saving…");
        Some(text)
    }

    pub(crate) fn retry(&mut self) {
        for draft in self.drafts.values_mut() {
            draft.queued = Some(draft.answer.clone());
        }
    }

    pub(crate) fn retryable(&self) -> bool {
        !self.pending() && self.drafts.values().any(|d| d.failed)
    }

    pub(crate) fn failed(&mut self) {
        self.saving = None;
        self.message = None;
        for draft in self.drafts.values_mut() {
            draft.failed = true;
        }
    }

    pub fn acknowledge(&mut self, hash: String) {
        if let Some(save) = &mut self.saving {
            save.ack = Some(hash);
        }
    }

    pub(crate) fn matches_save(&self, instance: &str, doc: &Document) -> bool {
        self.saving.as_ref().is_some_and(|s| {
            s.instance == instance && s.base.source == doc.source && s.text == doc.text
        })
    }

    /// Whether a save still needs its receipt or the document it wrote.
    fn waiting(&self, instance: &str, doc: Option<&Arc<Document>>, completed: u64) -> bool {
        self.saving.as_ref().is_some_and(|save| {
            save.ack.is_none()
                || !doc.is_some_and(|d| self.matches_save(instance, d))
                    && doc.is_some_and(|d| d.hash == save.base.hash)
                    && save.completed == completed
                    && instance == save.instance
        })
    }

    /// Whether `reconcile` would change anything, so shared drafts are copied only when it would.
    fn reconciles(&self, instance: &str, doc: Option<&Arc<Document>>, completed: u64) -> bool {
        let Some(save) = &self.saving else {
            return false;
        };
        !self.waiting(instance, doc, completed)
            || doc.is_some_and(|doc| {
                doc.hash != save.base.hash
                    && self.matches_save(instance, doc)
                    && self
                        .drafts
                        .values()
                        .any(|draft| draft.current(instance, &save.base))
            })
    }

    // The receipt and the matching document arrive on different channels.
    pub fn reconcile(
        &mut self,
        instance: &str,
        doc: Option<&Arc<Document>>,
        completed: u64,
    ) -> bool {
        let waiting = self.waiting(instance, doc, completed);
        let Some(save) = &self.saving else {
            return false;
        };
        let same = doc.is_some_and(|d| self.matches_save(instance, d));
        if same {
            for draft in self
                .drafts
                .values_mut()
                .filter(|d| d.current(instance, &save.base))
            {
                draft.hash = doc.unwrap().hash.clone();
            }
        }
        let Some(hash) = save.ack.as_ref().filter(|_| !waiting) else {
            return false;
        };
        let complete = same && doc.is_some_and(|d| &d.hash == hash);
        self.drafts.retain(|key, draft| {
            if draft.instance != save.instance {
                return true;
            }
            if draft.hash == save.base.hash {
                draft.hash = hash.clone();
            }
            !((complete || doc.is_none())
                && save.submitted.get(key).is_some_and(|old| {
                    *old == draft.answer && draft.queued.as_ref().is_none_or(|next| next == old)
                }))
        });
        self.saving = None;
        self.message = None;
        if !complete {
            self.failed();
        }
        complete
    }
}

impl Workbench {
    pub(crate) fn answer_key(&self, doc: &Document) -> Key {
        (self.view.chrome.slug.clone(), doc.source.clone())
    }
    pub(crate) fn edits(&self, doc: &Document) -> Option<&Arc<Answers>> {
        self.answers.get(&self.answer_key(doc))
    }
    /// The drafts for an open document, by its ID.
    pub(crate) fn shared_edits(&self, id: &str, cx: &App) -> Option<&Arc<Answers>> {
        let source = self.reader.read(cx).workspace.source(id)?;
        self.edits(&source.doc)
    }
    pub(crate) fn note_changed(&mut self, cx: &mut Context<Self>) {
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
        self.reader
            .update(cx, |pane, _| pane.workspace.cancel_advance());
        let Some(source) = self.reader.read(cx).workspace.source(document) else {
            return;
        };
        let d = &source.doc;
        let Some(item) = source.artifact.item(key) else {
            return;
        };
        let mut answer = self
            .edits(d)
            .and_then(|e| e.drafts.get(key))
            .map_or_else(|| item.saved.clone(), |d| d.answer.clone());
        answer.note = field.text().to_owned();
        let edits = self.answers.entry(self.answer_key(d)).or_default();
        Arc::make_mut(edits).edit(&self.view.instance, d, item, answer);
    }

    pub(crate) fn blur_note(&mut self, cx: &mut Context<Self>) {
        let Editor::Note { document, key, .. } = &self.editor else {
            return;
        };
        let Some(source) = self.reader.read(cx).workspace.source(document) else {
            return;
        };
        let scope = self.answer_key(&source.doc);
        let Some(edits) = self
            .answers
            .get_mut(&scope)
            .filter(|edits| edits.drafts.contains_key(key))
        else {
            return;
        };
        Arc::make_mut(edits).commit(key);
        self.flush(&document.clone(), cx);
    }

    pub(crate) fn flush(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(source) = self.reader.read(cx).workspace.source(id) else {
            return;
        };
        let d = &source.doc;
        let key = self.answer_key(d);
        let Some(edits) = self.answers.get_mut(&key) else {
            return;
        };
        if self.view.selected_tab() != Some(id)
            || !matches!(self.view.status, State::Connected)
            || self.switching.is_some()
        {
            if !edits.drafts.is_empty() && !edits.pending() {
                Arc::make_mut(edits).failed();
            }
            return;
        }
        let completed = self.view.completed_saves.get(id).copied();
        if let Some(text) = Arc::make_mut(edits).begin(
            &self.view.instance,
            d,
            &source.artifact,
            completed.unwrap_or_default(),
        ) {
            self.submit(id, Review::Save(text), cx);
        }
    }

    pub(crate) fn sync_answers(&mut self, cx: &mut Context<Self>) {
        let slug = &self.view.chrome.slug;
        for source in self.reader.read(cx).workspace.tasks() {
            let key = (slug.clone(), source.doc.source.clone());
            let edits = self.answers.entry(key).or_default();
            if edits.initial.is_none() {
                Arc::make_mut(edits).initial_tasks(&source.artifact);
            }
        }
        let saving: Vec<_> = self
            .answers
            .iter()
            .filter(|(_, e)| e.saving.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        for key in saving {
            self.settle(&key, cx);
        }
    }

    fn settle(&mut self, key: &Key, cx: &mut Context<Self>) {
        let current = self.view.documents.iter().find(|(_, d)| {
            self.view.chrome.slug == key.0
                && d.source == key.1
                && matches!(self.view.status, State::Connected)
        });
        let completed = current
            .and_then(|(id, _)| self.view.completed_saves.get(id))
            .copied()
            .unwrap_or_default();
        let (instance, doc) = (&self.view.instance, current.map(|(_, d)| d));
        let edits = self.answers.get_mut(key).unwrap();
        if !edits.reconciles(instance, doc, completed)
            || !Arc::make_mut(edits).reconcile(instance, doc, completed)
        {
            return;
        }
        let id = current.unwrap().0.clone();
        if !edits.drafts.is_empty() {
            self.flush(&id, cx);
        } else if self.view.selected_tab() == Some(&id)
            && !self.searching()
            && self.switching.is_none()
        {
            self.reader
                .update(cx, |pane, cx| pane.change(cx, |ws| ws.after_save(&id)));
        }
    }

    pub(crate) fn submit(&mut self, id: &str, review: Review, cx: &mut Context<Self>) {
        let d = &self.view.documents[id];
        let key = self.answer_key(d);
        let notice = match &review {
            Review::Send(target) => {
                let edits = Arc::make_mut(self.answers.entry(key.clone()).or_default());
                edits.sending = true;
                edits.message = Some("Sending…");
                let source = self.reader.read(cx).workspace.source(id).unwrap();
                Some((target.lifetime.clone(), Notice::new(d, &source.artifact)))
            }
            Review::Save(_) => None,
        };
        let receive = self.commands.review(&self.view, id, review);
        let instance = self.view.instance.clone();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let result = receive.await;
            let _ = this.update(cx, |this, cx| {
                let edits = Arc::make_mut(this.answers.get_mut(&key).unwrap());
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

#[test]
fn todo_notices_compare_saved_items_with_the_initial_list_and_each_providers_last_confirmation() {
    let doc = Document {
        format: "markdown".into(),
        kind: Some("TODO".into()),
        text: "- [ ] Verify".into(),
        ..Default::default()
    };
    let initial = Artifact::parse(&doc);
    let mut edits = Answers::default();
    edits.initial_tasks(&initial);
    assert!(edits.unchanged("here", "one", &doc, &initial));
    let saved = Document {
        text: "- [x] Verify".into(),
        ..doc.clone()
    };
    let current = Artifact::parse(&saved);
    edits.initial_tasks(&current);
    assert!(!edits.unchanged("here", "one", &saved, &current));
    edits.sent("here".into(), "one".into(), Notice::new(&saved, &current));
    assert!(edits.unchanged("here", "one", &saved, &current));
    assert!(!edits.unchanged("here", "two", &saved, &current));
    assert!(!edits.unchanged("here", "one", &doc, &initial));
}

#[test]
fn saving_another_item_keeps_the_failed_decision_retryable() {
    let doc = Arc::new(Document {
        format: "markdown".into(),
        kind: Some("TODO".into()),
        text: "- [ ] One\n- [ ] Two".into(),
        hash: "base".into(),
        ..Default::default()
    });
    let items = Artifact::parse(&doc);
    let mut edits = Answers::default();
    let done = Answer {
        choice: "done".into(),
        note: String::new(),
    };
    let pick = |edits: &mut Answers, n: usize| {
        let item = &items.items[n];
        edits.edit("here", &doc, item, done.clone());
        edits.commit(&item.key);
        edits.begin("here", &doc, &items, 0).unwrap()
    };
    pick(&mut edits, 0);
    edits.failed();
    let text = pick(&mut edits, 1);
    assert_eq!(text, "- [ ] One\n- [x] Two");
    let next = Arc::new(Document {
        text,
        hash: "new".into(),
        ..(*doc).clone()
    });
    edits.acknowledge(next.hash.clone());
    assert!(edits.reconcile("here", Some(&next), 1));
    assert!(edits.retryable());
    edits.retry();
    assert_eq!(
        edits
            .begin("here", &next, &Artifact::parse(&next), 1)
            .unwrap(),
        "- [x] One\n- [x] Two"
    );
}
