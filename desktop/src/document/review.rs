use super::*;
use crate::{
    answers::{Answers, Finding},
    artifacts::{Answer, Artifact, Item, Kind, Screen},
    terminal::Target,
};

#[derive(Default)]
pub(super) struct Reading {
    pub plain: bool,
    automatic: bool,
    pub advance: Option<String>,
    pub index: usize,
    /// The sections opened by hand, or by the agent pointing at them.
    pub expanded: std::collections::HashSet<usize>,
    /// The section that holds the current match, open until Find moves on.
    pub found: Option<usize>,
    pub position: Option<ListOffset>,
    pub returning: Option<(String, String)>,
    pub follow: bool,
    pub list: bool,
    pub collapsed: bool,
    pub focus: Option<gpui::FocusHandle>,
    /// The to-do last ticked from the keyboard, whose box keeps the focus.
    pub ticked: Option<(String, gpui::FocusHandle)>,
    pub reasons: bool,
}

impl Reading {
    pub fn first(a: &Artifact) -> Self {
        let next = a.items.iter().position(|i| !i.answered());
        Self {
            index: next.unwrap_or_default(),
            list: matches!(a.kind, Some(Kind::Audit | Kind::Spec | Kind::Plan)),
            collapsed: a.kind == Some(Kind::Research)
                || a.kind == Some(Kind::Todo) && next.is_none(),
            ..Default::default()
        }
    }
    pub fn opened(&self, section: usize) -> bool {
        self.found == Some(section) || self.expanded.contains(&section)
    }
    pub fn reveal(&mut self, a: &Artifact, line: usize) {
        self.advance = None;
        self.focus = None;
        self.reasons = false;
        if self.plain && !self.automatic {
            return;
        }
        self.plain = false;
        self.automatic = false;
        if matches!(a.kind, Some(Kind::Plan | Kind::Spec)) {
            self.follow = false;
            if let Some(n) = a.screens.iter().position(|&p| a.range(p).contains(&line)) {
                self.index = n;
                self.list = false;
            } else if a.sections.first().is_none_or(|s| line < s.lines.start)
                || a.introduction.as_ref().is_some_and(|r| r.contains(&line))
            {
                self.list = true;
            } else {
                self.plain = true;
                self.automatic = true;
            }
        } else if let Some(i) = a.items.iter().rposition(|item| item.lines.contains(&line)) {
            self.index = i;
            self.list = false;
            self.collapsed = false;
        } else if a.kind == Some(Kind::Audit) {
            self.plain = true;
            self.automatic = true;
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum Op {
    Plain(bool),
    At(usize),
    Jump(usize),
    Reasons,
    All(bool),
    Follow,
    List,
    Pick(String),
    /// Finishes a to-do, or reopens it.
    Tick(usize, bool),
    Note,
    Save,
    CopyDraft(String),
    CopyTask(usize, String),
    /// Opens a path from a finding, in the editor.
    Locate(String),
    Discard(String),
    Reapply(String),
    CopyLost(Finding),
    DiscardLost(Finding),
    Send(Option<Target>),
    Zoom(usize, i32),
    Full(usize),
    Source(usize),
}

impl Reader {
    pub(super) fn structured(&self) -> Option<Kind> {
        let a = &self.source.artifact;
        if self.review.plain {
            return None;
        }
        match a.kind? {
            Kind::Spec if a.items.is_empty() && a.decisions.is_empty() => None,
            Kind::Plan | Kind::Research if a.sections.is_empty() => None,
            kind => Some(kind),
        }
    }
    pub(super) fn item(&self) -> Option<&Item> {
        self.source.artifact.items.get(self.review.index)
    }
    /// The item drawn with its note and choices.
    pub(super) fn on_screen(&self) -> Option<&Item> {
        let kind = self.structured()?;
        let open = if kind == Kind::Todo {
            !self.review.collapsed
        } else {
            !self.review.list
        };
        self.item().filter(|_| open)
    }

    /// A finding's impact, when its group heading does not already say it.
    pub(super) fn shown_impact(&self, item: &Item) -> Option<&'static str> {
        item.impact.filter(|_| self.source.doc.by_section)
    }
    pub(super) fn progress(&self) -> Option<usize> {
        let a = &self.source.artifact;
        a.screens.iter().position(|p| {
            matches!(*p, Screen::Section(i) if {
                let s=&a.sections[i]; s.phase.is_some() && (s.met<s.total || s.total==0)
            })
        })
    }
    fn turn(&mut self, index: usize) {
        if let Some(line) = self.open(index) {
            self.reveal(line);
        }
    }
    /// Opens a section or item where it is. Returns the line to scroll to, if it should move.
    fn open(&mut self, index: usize) -> Option<usize> {
        let a = &self.source.artifact;
        self.review.advance = None;
        self.review.focus = None;
        self.review.reasons = false;
        self.review.follow = false;
        if a.kind == Some(Kind::Research) {
            let open = self.review.opened(index);
            self.review.found.take_if(|found| *found == index);
            self.review.expanded.remove(&index);
            if !open {
                self.review.expanded.insert(index);
            }
            self.scroll.remeasure();
            return None;
        }
        if a.kind == Some(Kind::Spec)
            && !self.review.list
            && let Some(item) = self.item()
        {
            self.review.returning = Some((item.key.clone(), item.title.clone()));
        }
        self.review.list = false;
        self.review.collapsed = false;
        self.review.index = index;
        let line = a
            .screens
            .get(index)
            .map(|&p| a.range(p).start)
            .or_else(|| self.item().map(|i| i.lines.start))
            .unwrap_or_default();
        self.scroll.remeasure();
        Some(line)
    }
    pub(super) fn task_group_line(&self) -> Option<usize> {
        let a = &self.source.artifact;
        let at = self.item()?.lines.start;
        a.sections
            .iter()
            .find(|s| s.lines.contains(&at))
            .map(|s| s.lines.start)
            .or(a.title_line)
    }
    pub(super) fn return_to_group(&mut self) {
        let a = &self.source.artifact;
        let line = if a.kind == Some(Kind::Audit) {
            self.review.list = true;
            a.list_lines.get(self.review.index).copied()
        } else {
            self.review.collapsed = true;
            self.task_group_line()
                .or_else(|| self.item().map(|i| i.lines.start))
        };
        self.scroll.remeasure();
        self.reveal(line.unwrap_or_default());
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
            self.return_to_group();
        }
    }
}

/// What a review rule needs from outside the reader. A drawing passes the pushed values and an
/// activation passes the live ones.
pub(crate) struct Scope<'a> {
    pub selected: Option<&'a str>,
    pub connected: bool,
    pub instance: &'a str,
    pub edits: Option<&'a Answers>,
    pub target: Result<&'a Target, &'static str>,
}

/// What to show for an item.
pub(crate) struct Showing {
    /// The saved choice, or the new one while its save runs.
    pub choice: String,
    /// The note as typed.
    pub note: String,
    /// A choice that is not in the file, nor on its way there.
    pub unsaved: Option<String>,
    pub failure: Option<&'static str>,
}

impl Scope<'_> {
    pub fn showing(&self, doc: &Document, item: &Item) -> Showing {
        let saved = item.saved.clone();
        let Some((edits, draft)) = self
            .edits
            .and_then(|e| Some((e, e.drafts.get(&item.key)?)))
            .filter(|(_, d)| d.current(self.instance, doc))
        else {
            return Showing {
                choice: saved.choice,
                note: saved.note,
                unsaved: None,
                failure: None,
            };
        };
        let Answer { choice, note } = draft.answer.clone();
        let (choice, unsaved) = if edits.saving(&item.key) || choice == saved.choice {
            (choice, None)
        } else {
            (saved.choice, Some(choice))
        };
        Showing {
            choice,
            note,
            unsaved,
            failure: edits.failure(&item.key),
        }
    }
}

impl Reader {
    pub(super) fn send_status<'a>(&self, scope: &Scope<'a>) -> Result<&'a Target, &'static str> {
        let doc = &self.source.doc;
        let a = &self.source.artifact;
        if let Some(edits) = scope.edits
            && (edits.pending() || !edits.drafts.is_empty())
        {
            let shown = self.on_screen().map(|item| item.key.as_str());
            return Err(edits.message.unwrap_or(
                if edits.failed_beside(scope.instance, doc, a, shown) {
                    crate::answers::SAVE_FAILED
                } else {
                    "Not saved"
                },
            ));
        }
        if !a.can_send() {
            return Err(match a.kind {
                Some(Kind::Audit) => "Nothing accepted yet",
                Some(Kind::Spec) => "No answers yet",
                _ => "Nothing new to tell it",
            });
        }
        let target = scope.target?;
        if scope
            .edits
            .is_some_and(|e| e.unchanged(scope.instance, &target.lifetime, doc, a))
        {
            return Err(if a.kind == Some(Kind::Todo) {
                "Nothing new to tell it"
            } else {
                "Sent"
            });
        }
        Ok(target)
    }

    fn review_enabled(&self, scope: &Scope, hash: &str, op: &Op) -> bool {
        let d = &self.source.doc;
        let a = &self.source.artifact;
        if d.hash != hash {
            return false;
        }
        let e = scope.edits;
        let pending = e.is_some_and(Answers::pending);
        let conflicted = |key: &str| e.is_some_and(|e| e.conflicted(scope.instance, d, a, key));
        match op {
            Op::Save => {
                scope.connected
                    && !pending
                    && e.is_some_and(|e| e.drafts.keys().any(|key| !conflicted(key)))
            }
            Op::Send(target) => self
                .send_status(scope)
                .is_ok_and(|ready| Some(ready) == target.as_ref()),
            Op::Note | Op::Pick(_) => {
                self.item().is_some_and(|item| !conflicted(&item.key))
                    && !self.review.list
                    && !self.review.plain
            }
            Op::Tick(i, _) => {
                self.structured() == Some(Kind::Todo)
                    && a.items.get(*i).is_some_and(|item| !conflicted(&item.key))
            }
            Op::Discard(key) | Op::CopyDraft(key) | Op::Reapply(key) => {
                conflicted(key)
                    && e.is_some_and(|e| {
                        !e.saving(key)
                            && (!matches!(op, Op::Reapply(_))
                                || a.item(key).is_some_and(|i| e.drafts[key].compatible(i)))
                    })
            }
            Op::Jump(i) => *i < a.items.len(),
            Op::At(i) => *i < a.items.len().max(a.sections.len()).max(a.screens.len()),
            _ => true,
        }
    }

    fn turn_to(&mut self, op: Op) {
        match op {
            Op::At(i) => self.turn(i),
            Op::Reasons => self.review.reasons = !self.review.reasons,
            Op::All(open) => {
                self.review.expanded.clear();
                self.review.found = None;
                if open {
                    self.review
                        .expanded
                        .extend(0..self.source.artifact.sections.len());
                }
            }
            Op::Follow => {
                let track = !self.review.follow;
                if track && let Some(n) = self.progress() {
                    self.turn(n);
                }
                self.review.follow = track;
            }
            Op::List => {
                if self.source.artifact.kind == Some(Kind::Spec)
                    && !self.review.list
                    && let Some(q) = self.item()
                {
                    self.review.returning = Some((q.key.clone(), q.title.clone()));
                }
                self.review.list = true;
                self.review.follow = false;
                self.reveal(0);
            }
            Op::Plain(plain) => {
                if self.review.plain == plain {
                    return;
                }
                self.review.follow = false;
                self.review.plain = plain;
                self.review.automatic = false;
                let here = self.scroll.logical_scroll_top();
                if let Some(offset) = self.review.position.replace(here) {
                    self.scroll.scroll_to(offset);
                } else {
                    self.reveal(0);
                }
            }
            _ => self.diagram_action(op),
        }
        self.scroll.remeasure();
    }
}

impl Workspace {
    /// Whether a control on document `id` may act. Drawing and activation both ask here.
    pub fn enabled(&self, scope: &Scope, intent: &Intent) -> bool {
        scope.connected
            && match intent {
                Intent::Review(id, hash, op) => self.review_enabled(scope, id, hash, op),
                Intent::Search(id, _) => {
                    self.readers.get(id).is_some_and(|r| !r.matches.is_empty())
                }
                _ => true,
            }
    }
    pub fn review_enabled(&self, scope: &Scope, id: &str, hash: &str, op: &Op) -> bool {
        scope.selected == Some(id)
            && self
                .readers
                .get(id)
                .is_some_and(|r| r.review_enabled(scope, hash, op))
    }
    /// What Left, Right or Escape does in document `id` when it shows one finding. Nothing is
    /// before the first finding or after the last.
    pub fn finding_step(&self, id: &str, key: &str) -> Option<Intent> {
        let r = self.readers.get(id)?;
        if r.structured() != Some(Kind::Audit) || r.drawings.full.is_some() {
            return None;
        }
        r.on_screen()?;
        let op = match key {
            "left" => Op::At(r.review.index.checked_sub(1)?),
            "right" => {
                Op::At(Some(r.review.index + 1).filter(|n| *n < r.source.artifact.items.len())?)
            }
            "escape" => Op::List,
            _ => return None,
        };
        Some(Intent::Review(id.into(), r.source.doc.hash.clone(), op))
    }
    pub fn source(&self, id: &str) -> Option<Rc<Source>> {
        Some(self.readers.get(id)?.source.clone())
    }
    /// The item that document `id` is open at.
    pub fn index(&self, id: &str) -> usize {
        self.readers[id].review.index
    }
    /// Every open document that takes answers, by ID.
    pub fn reviewed(&self) -> impl Iterator<Item = (String, Rc<Source>)> {
        self.readers
            .iter()
            .filter(|(_, r)| {
                matches!(
                    r.source.artifact.kind,
                    Some(Kind::Todo | Kind::Audit | Kind::Spec)
                )
            })
            .map(|(id, r)| (id.clone(), r.source.clone()))
    }
    /// Sets the item whose saved answer moves the reader on to the next one.
    pub fn advance(&mut self, id: &str, key: Option<String>) {
        if let Some(r) = self.readers.get_mut(id) {
            r.review.advance = key;
        }
    }
    pub fn after_save(&mut self, id: &str) {
        if let Some(r) = self.readers.get_mut(id) {
            r.after_save();
        }
    }
    pub fn keep_ticked(&mut self, id: &str, index: usize, focus: gpui::FocusHandle) {
        if let Some(r) = self.readers.get_mut(id) {
            let item = r.source.artifact.items.get(index);
            r.review.ticked = item.map(|item| (item.key.clone(), focus));
        }
    }
    /// Opens an item where it is, without scrolling to it.
    pub fn unfold(&mut self, id: &str, index: usize) {
        if let Some(r) = self.readers.get_mut(id) {
            r.open(index);
        }
    }
    pub fn turn(&mut self, id: &str, index: usize) {
        if let Some(r) = self.readers.get_mut(id) {
            r.turn(index);
        }
    }
    /// Moves around a document. Returns `focus` if a control that takes it replaced the one used.
    pub fn navigate(
        &mut self,
        id: &str,
        op: Op,
        focus: gpui::FocusHandle,
    ) -> Option<gpui::FocusHandle> {
        let r = self.readers.get_mut(id)?;
        let kind = r.source.artifact.kind;
        match op {
            Op::Jump(i) => r.turn(i),
            Op::List if kind == Some(Kind::Audit) => r.return_to_group(),
            Op::At(i) if kind == Some(Kind::Todo) && i == r.review.index && !r.review.collapsed => {
                r.return_to_group()
            }
            op => {
                r.turn_to(op);
                return None;
            }
        }
        r.review.focus = Some(focus.clone());
        Some(focus)
    }
}
