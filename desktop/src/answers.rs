use crate::artifacts::{Answer, Artifact, Item, Kind};
use qrouton_rpc::v1::Document;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Draft {
    pub title: String,
    pub answer: Answer,
    hash: String,
    instance: String,
}

impl Draft {
    pub fn current(&self, instance: &str, doc: &Document) -> bool {
        self.hash == doc.hash && self.instance == instance
    }
    pub fn copy(&self) -> String {
        [self.answer.choice.as_str(), self.answer.note.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub(crate) const SAVE_FAILED: &str = "Couldn’t save. Your draft is here.";

#[derive(Default)]
pub struct Answers {
    pub drafts: BTreeMap<String, Draft>,
    pub pending: bool,
    pub message: Option<&'static str>,
    pub sent: Option<Notice>,
}

pub struct Notice {
    pub instance: String,
    pub lifetime: String,
    pub hash: String,
}

impl Answers {
    pub fn notified(&self, instance: &str, lifetime: &str, hash: &str) -> bool {
        self.sent.as_ref().is_some_and(|sent| {
            sent.instance == instance && sent.lifetime == lifetime && sent.hash == hash
        })
    }
    pub fn edit(&mut self, instance: &str, doc: &Document, item: &Item, value: Answer) {
        self.message = None;
        let draft = self
            .drafts
            .entry(item.key.clone())
            .or_insert_with(|| Draft {
                title: item.title.clone(),
                answer: Default::default(),
                hash: doc.hash.clone(),
                instance: instance.into(),
            });
        draft.answer = value;
        if !self.pending && draft.current(instance, doc) && draft.answer == item.saved {
            self.drafts.remove(&item.key);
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
        if let Some(draft) = self.drafts.get_mut(&item.key) {
            draft.hash = doc.hash.clone();
            draft.instance = instance.into();
            draft.title = item.title.clone();
            if !item.accepts(&draft.answer.choice) {
                draft.answer.choice.clear();
            }
        }
    }
    pub fn prepare(&self, instance: &str, doc: &Document, artifact: &Artifact) -> Option<String> {
        if self.pending
            || self.drafts.is_empty()
            || self.conflicts(instance, doc, artifact).is_some()
        {
            return None;
        }
        let mut text = doc.text.clone();
        for item in artifact.items.iter().rev() {
            if let Some(draft) = self.drafts.get(&item.key) {
                text = item.replace(&text, &draft.answer)?;
            }
        }
        if artifact.kind != Some(Kind::Todo) {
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
                let expected = self
                    .drafts
                    .get(&before.key)
                    .map_or(&before.saved, |d| &d.answer);
                if before.key != after.key
                    || before.title != after.title
                    || after.saved.choice != expected.choice
                    || after.saved.note != expected.note.trim().replace("\r\n", "\n")
                {
                    return None;
                }
            }
        }
        Some(text)
    }
    pub fn saved(
        &mut self,
        instance: &str,
        base: &str,
        hash: &str,
        submitted: &BTreeMap<String, Draft>,
    ) {
        self.pending = false;
        self.drafts.retain(|key, draft| {
            if draft.instance != instance || draft.hash != base {
                return true;
            }
            if submitted
                .get(key)
                .is_some_and(|sent| sent.answer == draft.answer)
            {
                return false;
            }
            draft.hash = hash.into();
            true
        });
        self.message = self.drafts.is_empty().then_some("Saved");
    }
}
