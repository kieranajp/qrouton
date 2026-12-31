use crate::{
    artifacts::{Answer, Artifact, Item, Kind},
    document::choice_name,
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
    /// The saved answer this one replaces.
    saved: Answer,
    context: String,
    hash: String,
    instance: String,
    option: Option<String>,
    queued: Option<Answer>,
    /// The version the daemon refused to save over.
    refused: Option<String>,
    failed: Option<&'static str>,
}

impl Draft {
    /// The choice this draft would change, if any.
    pub(crate) fn chosen(&self) -> Option<&str> {
        (self.answer.choice != self.saved.choice).then_some(&self.answer.choice)
    }
    /// Says that what someone typed or chose is still here.
    pub(crate) fn safe(&self) -> String {
        let note = &self.answer.note;
        match (self.chosen().map(choice_name), note.is_empty()) {
            (Some(""), true) => "You cleared the decision".into(),
            (Some("") | None, false) => format!("Your note is safe: “{note}”"),
            (Some(choice), true) => format!("Your choice is safe: {choice}"),
            (Some(choice), false) => format!("Your choice is safe: {choice}, “{note}”"),
            (None, true) => "You cleared the note".into(),
        }
    }
    pub(crate) fn elsewhere(&self, instance: &str) -> bool {
        self.instance != instance
    }
    pub fn current(&self, instance: &str, doc: &Document) -> bool {
        self.hash == doc.hash && self.instance == instance
    }
    pub fn compatible(&self, item: &Item) -> bool {
        let choice = &self.answer.choice;
        self.title == item.title
            && (choice.is_empty() || item.accepts(choice))
            && self.option.as_deref() == item.option(choice)
    }
    pub fn copy(&self) -> String {
        // An open to-do has made no choice yet, unless this draft reopens it.
        let choice = (self.answer.choice != "open")
            .then_some(self.answer.choice.as_str())
            .or(self.chosen())
            .map_or("", choice_name);
        [choice, self.answer.note.as_str()]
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
    /// The version the drafts were last carried to.
    seen: Option<String>,
    initial: Option<Tasks>,
    /// An audit's findings in the last version seen.
    findings: Arc<Vec<Finding>>,
    /// Findings with a decision or a note that are no longer in the audit.
    pub(crate) lost: Vec<Finding>,
    sent: BTreeMap<(String, String), Notice>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Finding {
    pub key: String,
    /// The number the document gives it.
    pub id: String,
    pub title: String,
    body: String,
    pub answer: Answer,
}

impl Finding {
    pub fn decision(&self) -> &'static str {
        decision(&self.answer.choice)
    }
    pub fn copy(&self) -> String {
        let mut text = format!("{} — {}", self.id, self.title);
        for line in [self.decision(), &self.answer.note] {
            if !line.is_empty() {
                text.push('\n');
                text.push_str(line);
            }
        }
        text
    }
}

/// A saved triage choice in words.
pub(crate) fn decision(choice: &str) -> &'static str {
    match choice {
        "accept" => "Accepted",
        "reject" => "Rejected",
        "defer" => "Deferred",
        _ => "",
    }
}

#[derive(Clone)]
struct Save {
    instance: String,
    base: Arc<Document>,
    completed: u64,
    submitted: BTreeMap<String, Answer>,
    text: String,
    /// What the file holds for each submitted answer once it is saved.
    written: Tasks,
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
            saved: Answer::default(),
            context: String::new(),
            hash: String::new(),
            instance: String::new(),
            option: None,
            queued: None,
            refused: None,
            failed: Some(SAVE_FAILED),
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
                saved: item.saved.clone(),
                context: item.context().into(),
                hash: doc.hash.clone(),
                instance: instance.into(),
                option: None,
                queued: None,
                refused: None,
                failed: None,
            });
        draft.option = item.option(&value.choice).map(str::to_owned);
        draft.answer = value;
    }

    pub fn commit(&mut self, key: &str) {
        if let Some(draft) = self.drafts.get_mut(key) {
            draft.queued = Some(draft.answer.clone());
            draft.refused = None;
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
            .find(|(key, _)| self.conflicted(instance, doc, artifact, key))
    }

    /// How many answers have no question left to go with.
    pub(crate) fn orphans(&self, instance: &str, doc: &Document, artifact: &Artifact) -> usize {
        let gone = |key: &str, draft: &Draft| {
            !self.saving(key)
                && self.conflicted(instance, doc, artifact, key)
                && artifact.item(key).is_none_or(|i| i.title != draft.title)
        };
        self.drafts.iter().filter(|(k, d)| gone(k, d)).count()
    }

    /// The conflict to settle first: one of `keys` if it is in conflict, or else any.
    pub(crate) fn conflict(
        &self,
        instance: &str,
        doc: &Document,
        artifact: &Artifact,
        keys: [Option<&str>; 2],
    ) -> Option<(&String, &Draft)> {
        keys.into_iter()
            .flatten()
            .find(|key| self.conflicted(instance, doc, artifact, key))
            .and_then(|key| self.drafts.get_key_value(key))
            .or_else(|| self.conflicts(instance, doc, artifact))
    }

    /// Why the answer for `key` is not in the file, if saving it failed.
    pub(crate) fn failure(&self, key: &str) -> Option<&'static str> {
        self.drafts
            .get(key)
            .filter(|_| !self.saving(key))
            .and_then(|draft| draft.failed)
    }

    /// Whether an answer other than the one for `key` failed to save.
    pub(crate) fn failed_beside(
        &self,
        instance: &str,
        doc: &Document,
        artifact: &Artifact,
        key: Option<&str>,
    ) -> bool {
        !self.pending()
            && self.drafts.iter().any(|(k, draft)| {
                draft.failed.is_some()
                    && key != Some(k)
                    && !self.conflicted(instance, doc, artifact, k)
            })
    }

    /// Whether the draft for `key` no longer fits the document on screen.
    pub(crate) fn conflicted(
        &self,
        instance: &str,
        doc: &Document,
        artifact: &Artifact,
        key: &str,
    ) -> bool {
        self.drafts
            .get(key)
            .is_some_and(|d| !d.current(instance, doc) || artifact.item(key).is_none())
    }

    /// Moves each draft to a new version of its document if its own item is unchanged there.
    /// The rest stay behind, in conflict.
    pub fn carry(&mut self, instance: &str, doc: &Document, artifact: &Artifact) {
        self.seen = Some(doc.hash.clone());
        if artifact.kind == Some(Kind::Audit) {
            self.remember(artifact);
        }
        let save = self.saving.as_ref().filter(|s| s.instance == instance);
        let own = save.is_some_and(|s| s.text == doc.text);
        self.drafts.retain(|key, draft| {
            if draft.hash == doc.hash {
                return true;
            }
            let Some(item) = artifact
                .item(key)
                .filter(|item| item.title == draft.title && (own || !item.twin))
            else {
                return true;
            };
            if item.saved == item.settled(&draft.answer) {
                return false;
            }
            let landed = save.is_some_and(|s| s.written.get(key) == Some(&item.saved));
            if item.context() == draft.context && (landed || item.saved == draft.saved) {
                draft.saved = item.saved.clone();
                draft.hash = doc.hash.clone();
            }
            true
        });
    }

    /// Notes findings with a decision or a note that the audit no longer has. Each finding is paired with one item, so two
    /// with the same title cannot stand in for each other.
    fn remember(&mut self, a: &Artifact) {
        let now = Vec::from_iter(a.items.iter().map(|item| Finding {
            key: item.key.clone(),
            id: item.id.clone(),
            title: item.title.clone(),
            body: item.body().into(),
            answer: item.saved.clone(),
        }));
        let mut free: HashMap<&str, Vec<&Finding>> = HashMap::new();
        for item in &now {
            free.entry(&item.title).or_default().push(item);
        }
        let mut take = |old: &Finding, fits: fn(&Finding, &Finding) -> bool| {
            free.get_mut(old.title.as_str()).is_some_and(|items| {
                let at = items.iter().position(|item| fits(old, item));
                at.map(|at| items.remove(at)).is_some()
            })
        };
        let last = self.findings.clone();
        let mut gone = Vec::from_iter(last.iter());
        // The number comes late, because another finding can take it.
        let fits: [fn(&Finding, &Finding) -> bool; 6] = [
            |old, item| old.key == item.key && old.body == item.body && old.answer == item.answer,
            |old, item| old.body == item.body && old.answer == item.answer,
            |old, item| old.key == item.key && old.body == item.body,
            |old, item| old.body == item.body,
            |old, item| old.key == item.key,
            |old, item| old.answer == item.answer,
        ];
        for fits in fits {
            gone.retain(|old| !take(old, fits));
        }
        gone.retain(|old| !take(old, |_, _| true));
        self.lost.retain(|old| !take(old, |_, _| true));
        // What is left under the same number with the same answer has only a new title.
        let renamed = |old: &Finding| {
            free.values()
                .flatten()
                .any(|item| item.id == old.id && item.answer == old.answer)
        };
        for old in gone {
            if old.answer != Answer::default() && !renamed(old) {
                self.lost.push(old.clone());
            }
        }
        self.findings = Arc::new(now);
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
        if self.pending() {
            return None;
        }
        let drafts: Tasks = self
            .drafts
            .iter()
            .filter(|(key, _)| !self.conflicted(instance, doc, artifact, key))
            .map(|(key, d)| (key.clone(), d.answer.clone()))
            .collect();
        if drafts.is_empty() {
            return None;
        }
        Self::replace(doc, artifact, &drafts).map(|(text, _)| text)
    }

    fn replace(doc: &Document, artifact: &Artifact, drafts: &Tasks) -> Option<(String, Tasks)> {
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
            let expected = drafts
                .get(&before.key)
                .map_or_else(|| before.saved.clone(), |draft| before.settled(draft));
            if before.key != after.key || before.title != after.title || after.saved != expected {
                return None;
            }
        }
        let written = tasks(&checked)
            .into_iter()
            .filter(|(key, _)| drafts.contains_key(key))
            .collect();
        Some((text, written))
    }

    /// Decided answers that this version of the document can take.
    fn ready(&self, instance: &str, doc: &Document, a: &Artifact) -> Vec<String> {
        let ready = self.drafts.iter().filter(|(key, draft)| {
            draft.queued.is_some()
                && draft.refused.as_ref() != Some(&doc.hash)
                && !self.conflicted(instance, doc, a, key)
        });
        ready.map(|(key, _)| key.clone()).collect()
    }

    /// Whether the drafts were last checked against another version of the document.
    fn behind(&self, doc: &Document) -> bool {
        self.seen.as_ref() != Some(&doc.hash)
    }

    pub fn begin(
        &mut self,
        instance: &str,
        doc: &Arc<Document>,
        a: &Artifact,
        completed: u64,
    ) -> Option<String> {
        if self.pending() {
            return None;
        }
        let ready = self.ready(instance, doc, a);
        if ready.is_empty() {
            return None;
        }
        let mut submitted = Tasks::new();
        for key in ready {
            let draft = self.drafts.get_mut(&key).unwrap();
            (draft.refused, draft.failed) = (None, None);
            submitted.insert(key, draft.queued.take().unwrap());
        }
        let mut made = Self::replace(doc, a, &submitted);
        if made.is_none() {
            // One answer that cannot be written must not hold back the rest.
            submitted.retain(|key, answer| {
                let alone = Tasks::from([(key.clone(), answer.clone())]);
                let fits = Self::replace(doc, a, &alone).is_some();
                if !fits {
                    self.drafts.get_mut(key).unwrap().failed = Some(INVALID);
                }
                fits
            });
            made = (!submitted.is_empty())
                .then(|| Self::replace(doc, a, &submitted))
                .flatten();
        }
        let Some((text, written)) = made else {
            for key in submitted.keys() {
                self.drafts.get_mut(key).unwrap().failed = Some(INVALID);
            }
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
            written,
            ack: None,
        });
        self.message = Some("Saving…");
        Some(text)
    }

    pub(crate) fn retry(&mut self) {
        for draft in self.drafts.values_mut() {
            draft.queued = Some(draft.answer.clone());
            draft.refused = None;
        }
    }

    pub(crate) fn retryable(&self) -> bool {
        !self.pending() && self.drafts.values().any(|d| d.failed.is_some())
    }

    /// Whether the answer for `key` is on its way to the file.
    pub(crate) fn saving(&self, key: &str) -> bool {
        self.saving
            .as_ref()
            .is_some_and(|s| s.submitted.contains_key(key))
            || self.pending() && self.drafts.get(key).is_some_and(|d| d.queued.is_some())
    }

    /// Offers whatever waits for a save again, because its document is out of reach.
    fn strand(&mut self) {
        for draft in self.drafts.values_mut() {
            if draft.queued.take().is_some() {
                draft.failed = Some(SAVE_FAILED);
            }
        }
    }

    /// Ends a save that did not happen, along with any waiting behind it.
    pub(crate) fn failed(&mut self) {
        let submitted = self.saving.take().map(|s| s.submitted).unwrap_or_default();
        self.message = None;
        self.strand();
        for key in submitted.keys() {
            if let Some(draft) = self.drafts.get_mut(key) {
                draft.failed = Some(SAVE_FAILED);
            }
        }
    }

    /// Leaves an answer its editor closed on, to be saved again by the person or after the save
    /// that is running.
    pub(crate) fn abandon(&mut self, key: &str) {
        if self.saving(key) {
            self.commit(key);
        } else if let Some(draft) = self.drafts.get_mut(key) {
            draft.queued = None;
            draft.failed = Some(SAVE_FAILED);
        }
    }

    /// Ends a save refused because the file changed. Each answer waits for a version of the
    /// document it has not been refused by.
    pub(crate) fn refuse(&mut self) {
        let Some(save) = self.saving.take() else {
            return;
        };
        (self.message, self.seen) = (None, None);
        for (key, answer) in save.submitted {
            if let Some(draft) = self.drafts.get_mut(&key) {
                draft.queued.get_or_insert(answer);
                draft.refused = Some(save.base.hash.clone());
                draft.failed = Some(SAVE_FAILED);
            }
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
            for (key, written) in &save.written {
                if let Some(draft) = self.drafts.get_mut(key) {
                    draft.saved = written.clone();
                }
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
            let Some(old) = save.submitted.get(key) else {
                return true;
            };
            let newest =
                *old == draft.answer && draft.queued.as_ref().is_none_or(|next| next == old);
            if newest && (complete || doc.is_none()) {
                return false;
            }
            draft.saved = save.written[key].clone();
            if !complete {
                draft.hash = hash.clone();
                draft.failed = newest.then_some(SAVE_FAILED);
            }
            true
        });
        self.saving = None;
        (self.message, self.seen) = (None, None);
        complete
    }
}

#[cfg(test)]
mod tests;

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
            typed,
        } = &mut self.editor
        else {
            return;
        };
        if field.composing() {
            return;
        }
        *typed = true;
        let (document, key, note) = (document.clone(), key.clone(), field.text().to_owned());
        self.reader
            .update(cx, |pane, _| pane.workspace.cancel_advance());
        let Some(source) = self.reader.read(cx).workspace.source(&document) else {
            return;
        };
        let d = &source.doc;
        let scope = self.answer_key(d);
        if let Some(edits) = self
            .answers
            .get_mut(&scope)
            .filter(|e| e.conflicted(&self.view.instance, d, &source.artifact, &key))
        {
            let draft = Arc::make_mut(edits).drafts.get_mut(&key).unwrap();
            draft.answer.note = note;
            return;
        }
        let Some(item) = source.artifact.item(&key) else {
            return;
        };
        let mut answer = self
            .edits(d)
            .and_then(|e| e.drafts.get(&key))
            .map_or_else(|| item.saved.clone(), |d| d.answer.clone());
        answer.note = note;
        let edits = self.answers.entry(scope).or_default();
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
        let sources = Vec::from_iter(self.reader.read(cx).workspace.reviewed());
        for (id, source) in sources {
            let key = self.answer_key(&source.doc);
            if source.artifact.kind == Some(Kind::Todo) {
                let edits = self.answers.entry(key.clone()).or_default();
                if edits.initial.is_none() {
                    Arc::make_mut(edits).initial_tasks(&source.artifact);
                }
            }
            if source.artifact.kind == Some(Kind::Audit) {
                self.answers.entry(key.clone()).or_default();
            }
            if let Some(edits) = self.answers.get_mut(&key)
                && edits.saving.is_none()
                && edits.behind(&source.doc)
            {
                Arc::make_mut(edits).carry(&self.view.instance, &source.doc, &source.artifact);
                self.flush_ready(&id, cx);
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

    /// Sends what waits for this version of the document.
    fn flush_ready(&mut self, id: &str, cx: &mut Context<Self>) {
        let ready = self
            .reader
            .read(cx)
            .workspace
            .source(id)
            .is_some_and(|source| {
                self.edits(&source.doc).is_some_and(|edits| {
                    !edits
                        .ready(&self.view.instance, &source.doc, &source.artifact)
                        .is_empty()
                })
            });
        if ready {
            self.flush(id, cx);
        }
    }

    /// Ends a save once its receipt and its document agree, and moves the other drafts along.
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
        let started = edits.saving.is_some();
        if edits.reconciles(instance, doc, completed) {
            Arc::make_mut(edits).reconcile(instance, doc, completed);
        }
        let ended = started && edits.saving.is_none();
        let Some(id) = current.map(|(id, _)| id.clone()) else {
            if ended {
                Arc::make_mut(edits).strand();
            }
            return;
        };
        if edits.behind(doc.unwrap())
            && let Some(source) = self.reader.read(cx).workspace.source(&id)
        {
            Arc::make_mut(edits).carry(instance, &source.doc, &source.artifact);
        }
        if !edits.drafts.is_empty() {
            self.flush_ready(&id, cx);
        } else if ended
            && self.view.selected_tab() == Some(&id)
            && !self.searching()
            && self.switching.is_none()
        {
            self.reader
                .update(cx, |pane, cx| pane.change(cx, |ws| ws.after_save(&id)));
        }
    }

    /// Saves what was decided during a send, or offers it again if its document is out of reach.
    pub(crate) fn after_send(&mut self, key: &Key, cx: &mut Context<Self>) {
        let here = self.view.chrome.slug == key.0;
        let mut documents = self.view.documents.iter();
        let id = documents
            .find(|(_, d)| here && d.source == key.1)
            .map(|(id, _)| id.clone())
            .filter(|id| self.reader.read(cx).workspace.source(id).is_some());
        if let Some(id) = id {
            self.flush(&id, cx);
        } else {
            Arc::make_mut(self.answers.get_mut(key).unwrap()).strand();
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
                    this.after_send(&key, cx);
                } else if let Ok(Ok(Some(hash))) = result {
                    edits.acknowledge(hash);
                    this.settle(&key, cx);
                } else if matches!(result, Ok(Err(ref e)) if e.code() == tonic::Code::Aborted) {
                    edits.refuse();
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
