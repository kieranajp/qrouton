use super::*;
use gpui::EntityId;
use std::{collections::BTreeMap, future::Future};
use tonic::{Code, Status};

pub(super) type Overrides = BTreeMap<String, Vec<String>>;

/// What an edit, or a message about one, belongs to. A row is known by its first field.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Target {
    Editor,
    Chime,
    Root,
    Thoughts,
    Json,
    Command(String),
    NewOwner,
    Owner(String),
    Shared(EntityId),
    Sticker(EntityId),
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Edit<T> {
    pub old: T,
    pub new: T,
}

/// An item that is added, changed or removed. Only a new one uses the place.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Entry<T> {
    pub old: Option<T>,
    pub new: Option<T>,
    pub at: usize,
}

/// One setting, as the user last saw it saved and as they want it.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Change {
    Editor(Edit<String>),
    Chime(Edit<bool>),
    Root(Edit<String>),
    Thoughts(Edit<String>),
    /// Only the runners that differ count.
    Commands(Edit<Overrides>),
    Owner(Entry<String>),
    Shared(Entry<v1::ThoughtsRow>),
    Sticker(Entry<v1::Sticker>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Applied {
    Made,
    Already,
    /// The item is neither what the user saw nor what they want.
    Clash,
}

pub(super) trait Item: Clone {
    /// Whether these are one item, whatever has changed in it.
    fn is(&self, other: &Self) -> bool;
    fn same(&self, other: &Self) -> bool;
}

impl Item for String {
    fn is(&self, other: &Self) -> bool {
        self.eq_ignore_ascii_case(other)
    }
    fn same(&self, other: &Self) -> bool {
        self.is(other)
    }
}

impl Item for v1::ThoughtsRow {
    fn is(&self, other: &Self) -> bool {
        self.id.trim() == other.id.trim()
    }
    fn same(&self, other: &Self) -> bool {
        let orgs = |row: &Self| {
            let mut names = Vec::new();
            for name in row.orgs.split(',').map(str::trim) {
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
            names.join(",")
        };
        self.is(other) && self.path.trim() == other.path.trim() && orgs(self) == orgs(other)
    }
}

impl Item for v1::Sticker {
    fn is(&self, other: &Self) -> bool {
        if self.id.is_empty() || other.id.is_empty() {
            alike(self, other)
        } else {
            self.id == other.id
        }
    }
    fn same(&self, other: &Self) -> bool {
        self.is(other) && alike(self, other)
    }
}

fn alike(a: &v1::Sticker, b: &v1::Sticker) -> bool {
    a.label.trim() == b.label.trim() && a.symbol == b.symbol && a.colour == b.colour
}

pub(super) fn same_command(a: &str, b: &str) -> bool {
    a.trim() == b.trim()
        || matches!((shlex::split(a), shlex::split(b)), (Some(a), Some(b)) if a == b)
}

pub(super) fn same_path(a: &str, b: &str) -> bool {
    a.trim() == b.trim()
}

impl<T: Clone> Edit<T> {
    fn apply(&self, to: &mut T, same: impl Fn(&T, &T) -> bool) -> Applied {
        if same(to, &self.new) {
            Applied::Already
        } else if same(to, &self.old) {
            *to = self.new.clone();
            Applied::Made
        } else {
            Applied::Clash
        }
    }
}

impl Edit<Overrides> {
    fn apply_to(&self, launch: &mut String) -> Applied {
        let Ok(mut stored) = agents::parse(launch) else {
            return Applied::Clash;
        };
        let mut made = false;
        for id in self.old.keys().chain(self.new.keys()) {
            let (old, new) = (self.old.get(id), self.new.get(id));
            let now = stored.get(id);
            if old == new || now == new {
                continue;
            }
            if now != old {
                return Applied::Clash;
            }
            match new {
                Some(args) => stored.insert(id.clone(), args.clone()),
                None => stored.remove(id),
            };
            made = true;
        }
        if !made {
            return Applied::Already;
        }
        *launch = agents::json(&stored);
        Applied::Made
    }
}

impl<T: Item> Entry<T> {
    pub fn add(new: T, at: usize) -> Self {
        let (old, new) = (None, Some(new));
        Self { old, new, at }
    }
    pub fn remove(old: T) -> Self {
        let (old, new) = (Some(old), None);
        Self { old, new, at: 0 }
    }
    fn apply(&self, list: &mut Vec<T>) -> Applied {
        let find = |item: &T| list.iter().position(|other| other.is(item));
        let wanted = self.new.as_ref();
        let place = wanted.and_then(find);
        if let (Some(place), Some(new)) = (place, wanted)
            && list[place].same(new)
        {
            return Applied::Already;
        }
        match (&self.old, wanted) {
            (None, None) => Applied::Already,
            (None, Some(new)) => {
                if place.is_some() {
                    return Applied::Clash;
                }
                list.insert(self.at.min(list.len()), new.clone());
                Applied::Made
            }
            (Some(old), new) => {
                let Some(place) = find(old) else {
                    return if new.is_none() {
                        Applied::Already
                    } else {
                        Applied::Clash
                    };
                };
                if !list[place].same(old) {
                    return Applied::Clash;
                }
                match new {
                    Some(new) => list[place] = new.clone(),
                    None => _ = list.remove(place),
                }
                Applied::Made
            }
        }
    }

    fn follow(&mut self, done: &Self, list: &[T]) {
        self.old = done.new.as_ref().map(|new| as_saved(new, list));
    }
}

/// What a save left of this item, with the ID it was given. The list was read after the
/// save, so a row that differs holds another window's change, which nobody here has seen.
fn as_saved<T: Item>(sent: &T, list: &[T]) -> T {
    let stored = list.iter().find(|item| item.same(sent));
    stored.unwrap_or(sent).clone()
}

impl Change {
    pub fn apply(&self, to: &mut v1::SettingsInput) -> Applied {
        match self {
            Self::Editor(edit) => edit.apply(&mut to.editor, |a, b| same_command(a, b)),
            Self::Chime(edit) => edit.apply(&mut to.chime, |a, b| a == b),
            Self::Root(edit) => edit.apply(&mut to.root, |a, b| same_path(a, b)),
            Self::Thoughts(edit) => {
                let thoughts = to.thoughts.get_or_insert_default();
                edit.apply(&mut thoughts.default_root, |a, b| same_path(a, b))
            }
            Self::Commands(edit) => edit.apply_to(&mut to.launch),
            Self::Owner(entry) => entry.apply(&mut to.orgs),
            Self::Shared(entry) => entry.apply(&mut to.thoughts.get_or_insert_default().roots),
            Self::Sticker(entry) => entry.apply(&mut to.stickers),
        }
    }

    /// Whether both would leave the same value behind.
    pub fn wants(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Editor(a), Self::Editor(b)) => a.new == b.new,
            (Self::Chime(a), Self::Chime(b)) => a.new == b.new,
            (Self::Root(a), Self::Root(b)) | (Self::Thoughts(a), Self::Thoughts(b)) => {
                a.new == b.new
            }
            (Self::Commands(a), Self::Commands(b)) => a.new == b.new,
            (Self::Owner(a), Self::Owner(b)) => a.new == b.new,
            (Self::Shared(a), Self::Shared(b)) => a.new == b.new,
            (Self::Sticker(a), Self::Sticker(b)) => a.new == b.new,
            _ => false,
        }
    }

    /// Takes what an earlier change to the same item left as the value to start from.
    fn follow(&mut self, done: &Self, view: &v1::SettingsView) {
        let roots = view.thoughts.as_ref().map_or(&[][..], |t| &t.roots);
        match (self, done) {
            (Self::Editor(next), Self::Editor(done)) => next.old = done.new.clone(),
            (Self::Chime(next), Self::Chime(done)) => next.old = done.new,
            (Self::Root(next), Self::Root(done)) | (Self::Thoughts(next), Self::Thoughts(done)) => {
                next.old = done.new.clone()
            }
            (Self::Commands(next), Self::Commands(done)) => next.old = done.new.clone(),
            (Self::Owner(next), Self::Owner(done)) => next.follow(done, &view.orgs),
            (Self::Shared(next), Self::Shared(done)) => next.follow(done, roots),
            (Self::Sticker(next), Self::Sticker(done)) => {
                next.follow(done, &view.stickers);
                if let (Some(old), Some(new)) = (&next.old, &mut next.new)
                    && new.id.is_empty()
                {
                    new.id.clone_from(&old.id);
                }
            }
            _ => (),
        }
    }

    /// What this removes, by the name that the user knows it by.
    pub fn removes(&self) -> Option<&str> {
        match self {
            Self::Owner(Entry {
                old: Some(name),
                new: None,
                ..
            }) => Some(name),
            Self::Shared(Entry {
                old: Some(row),
                new: None,
                ..
            }) => Some(&row.id),
            Self::Sticker(Entry {
                old: Some(sticker),
                new: None,
                ..
            }) => Some(&sticker.label),
            _ => None,
        }
    }
}

/// Where settings are kept.
pub(super) trait Store {
    fn load(&self) -> impl Future<Output = Result<v1::SettingsView, Status>> + Send;
    fn save(
        &self,
        base: &v1::SettingsView,
        draft: &v1::SettingsInput,
    ) -> impl Future<Output = Result<(bool, v1::SettingsView), Status>> + Send;
}

impl Store for Rpc {
    fn load(&self) -> impl Future<Output = Result<v1::SettingsView, Status>> + Send {
        crate::setup::load(self.clone())
    }
    fn save(
        &self,
        base: &v1::SettingsView,
        draft: &v1::SettingsInput,
    ) -> impl Future<Output = Result<(bool, v1::SettingsView), Status>> + Send {
        save_changes(self.clone(), base, draft)
    }
}

/// What came of a change, with the settings as they are now if they were read.
#[derive(Debug)]
pub(super) enum Outcome {
    Saved(Option<bool>, v1::SettingsView),
    Changed(v1::SettingsView),
    Refused(String),
    Unconfirmed(Option<v1::SettingsView>),
}

/// Compares a change that got no clear answer with what is stored.
pub(super) fn judge(change: &Change, view: v1::SettingsView) -> Outcome {
    match change.apply(&mut input_from(&view)) {
        Applied::Already => Outcome::Saved(None, view),
        Applied::Made => Outcome::Unconfirmed(Some(view)),
        Applied::Clash => Outcome::Changed(view),
    }
}

/// Saves one change and nothing else. If the settings changed underneath, it is made once
/// more on the new ones, as long as its own item is still what the user saw.
pub(super) async fn save_one(
    store: impl Store,
    mut view: v1::SettingsView,
    change: Change,
) -> Outcome {
    for _ in 0..2 {
        let mut input = input_from(&view);
        match change.apply(&mut input) {
            Applied::Already => return Outcome::Saved(None, view),
            Applied::Clash => (),
            Applied::Made => match store.save(&view, &input).await {
                Ok((restart, view)) => return Outcome::Saved(Some(restart), view),
                Err(error) if error.code() == Code::Aborted => (),
                Err(error) if qrouton_rpc::transient(&error) => {
                    let outcome = match store.load().await {
                        Ok(view) => judge(&change, view),
                        Err(_) => Outcome::Unconfirmed(None),
                    };
                    return match outcome {
                        // The daemon answered, so it knows why it saved nothing.
                        Outcome::Unconfirmed(Some(_))
                            if matches!(error.code(), Code::Unknown | Code::Internal) =>
                        {
                            Outcome::Refused(error.message().into())
                        }
                        outcome => outcome,
                    };
                }
                Err(error) => return Outcome::Refused(error.message().into()),
            },
        }
        view = match store.load().await {
            Ok(view) => view,
            Err(error) => return Outcome::Refused(error.message().into()),
        };
    }
    match judge(&change, view) {
        Outcome::Unconfirmed(_) => Outcome::Refused(KEEPS_CHANGING.into()),
        outcome => outcome,
    }
}

pub(super) struct Sent {
    pub target: Target,
    pub change: Change,
}

pub(super) enum Kind {
    Refused(String),
    Unconfirmed,
    Changed,
}

/// Why a change is not saved. It stays beside its field until the next try.
pub(super) struct Trouble {
    pub target: Target,
    pub change: Change,
    pub kind: Kind,
}

/// What goes on once nothing is left to save.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum After {
    Close,
    /// The main window closes, or all of qrouton does.
    Main {
        quit: bool,
    },
    Swap,
    Restart,
}

/// A row of fields that is saved as one item.
pub(super) trait Row: Sized {
    type Item: Item;
    fn new(item: Self::Item, cx: &mut App) -> Self;
    fn target(&self) -> Target;
    fn value(&self, cx: &App) -> Self::Item;
    fn set(&mut self, item: &Self::Item, cx: &mut App);
    /// The item as the user last saw it saved.
    fn seen(&self) -> Option<&Self::Item>;
    fn see(&mut self, item: Option<Self::Item>);
    /// Whether there is nothing in it to lose.
    fn empty(&self, cx: &App) -> bool;

    fn dirty(&self, cx: &App) -> bool {
        match self.seen() {
            Some(seen) => !self.value(cx).same(seen),
            None => !self.empty(cx),
        }
    }
    fn is(&self, item: &Self::Item) -> bool {
        self.seen().is_some_and(|seen| seen.is(item))
    }
}

/// Takes the saved list into the rows, and leaves alone what is typed and not saved.
pub(super) fn adopt_rows<R: Row>(
    rows: &mut Vec<R>,
    fresh: &[R::Item],
    waiting: impl Fn(&Target) -> bool,
    going: impl Fn(&R::Item) -> bool,
    cx: &mut App,
) {
    let mut before = std::mem::take(rows);
    for item in fresh.iter().filter(|item| !going(item)) {
        let Some(place) = before.iter().position(|row| row.is(item)) else {
            rows.push(R::new(item.clone(), cx));
            continue;
        };
        let mut row = before.remove(place);
        let dirty = row.dirty(cx);
        if !dirty {
            row.set(item, cx);
        }
        if !dirty || row.seen().is_some_and(|seen| seen.same(item)) {
            row.see(Some(item.clone()));
        }
        rows.push(row);
    }
    before.retain(|row| row.seen().is_none() || row.dirty(cx) || waiting(&row.target()));
    rows.append(&mut before);
}

fn saved_before<R: Row>(rows: &[R]) -> usize {
    rows.iter().filter(|row| row.seen().is_some()).count()
}

fn land<R: Row>(row: &mut R, sent: &Entry<R::Item>, stored: &[R::Item]) {
    if let Some(new) = &sent.new {
        row.see(Some(as_saved(new, stored)));
    }
}

pub(super) enum Removed {
    Owner(String),
    Shared(Shared),
    Sticker(Sticker),
}

pub(super) struct Undo {
    pub name: String,
    item: Removed,
    /// Its place among the rows, and among the saved ones.
    row: usize,
    at: usize,
}

impl Form {
    /// Takes in that a change was saved, for a row that may just have been removed.
    fn landed(
        &mut self,
        sent: &Sent,
        undo: Option<&mut Undo>,
        view: &v1::SettingsView,
        cx: &mut App,
    ) {
        let removed = undo.map(|undo| &mut undo.item);
        match &sent.change {
            Change::Editor(edit) => self.seen.editor = edit.new.clone(),
            Change::Root(edit) => self.seen.root = edit.new.clone(),
            Change::Thoughts(edit) => self.seen.thoughts = edit.new.clone(),
            Change::Commands(edit) => self.commands.landed(&sent.target, &edit.new),
            Change::Chime(_) => (),
            Change::Owner(entry) => {
                let added = entry.new.as_deref();
                if sent.target == Target::NewOwner
                    && added == Some(self.new_owner.read(cx).text().trim())
                {
                    self.new_owner
                        .update(cx, |field, cx| field.set(String::new(), cx));
                }
            }
            Change::Shared(entry) => {
                let roots = view.thoughts.as_ref().map_or(&[][..], |t| &t.roots);
                let removed = match removed {
                    Some(Removed::Shared(row)) => Some(row),
                    _ => None,
                };
                let mut rows = self.shared.iter_mut().chain(removed);
                if let Some(row) = rows.find(|row| row.target() == sent.target) {
                    land(row, entry, roots);
                }
            }
            Change::Sticker(entry) => {
                let removed = match removed {
                    Some(Removed::Sticker(row)) => Some(row),
                    _ => None,
                };
                let mut rows = self.stickers.iter_mut().chain(removed);
                if let Some(row) = rows.find(|row| row.target() == sent.target) {
                    land(row, entry, &view.stickers);
                }
            }
        }
    }
}

impl Settings {
    pub(super) fn saving(&self) -> bool {
        self.sending.is_some() || !self.waiting.is_empty()
    }

    fn drop_trouble(&mut self, target: &Target) {
        self.troubles.retain(|trouble| trouble.target != *target);
    }

    fn enqueue(&mut self, target: Target, change: Change, cx: &mut Context<Self>) {
        self.drop_trouble(&target);
        self.undo = None;
        self.saved = None;
        self.message.clear();
        let sent = Sent { target, change };
        match self.waiting.iter_mut().find(|w| w.target == sent.target) {
            Some(waiting) => *waiting = sent,
            None => self.waiting.push_back(sent),
        }
        self.pump(cx);
        cx.notify();
    }

    /// Saves this item if it has changed and is complete. Leaving a field is not explicit,
    /// so it never repeats a save that failed.
    pub(super) fn commit(&mut self, target: &Target, explicit: bool, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let sending = self.sending.as_ref().filter(|s| s.target == *target);
        let change = match form.draft(target, cx) {
            Draft::Ready(change) => change,
            Draft::Unfinished => return,
            // The value was put back while another was on its way.
            Draft::Same if sending.is_some() => match form.change(target, cx) {
                Some(change) => change,
                None => return,
            },
            Draft::Same => {
                self.waiting.retain(|waiting| waiting.target != *target);
                self.drop_trouble(target);
                return;
            }
        };
        let waiting = self.waiting.iter().find(|w| w.target == *target);
        if waiting.or(sending).is_some_and(|s| s.change.wants(&change)) {
            return;
        }
        let failed = self.troubles.iter().find(|t| t.target == *target);
        if !explicit && failed.is_some_and(|t| t.change.wants(&change)) {
            return;
        }
        self.enqueue(target.clone(), change, cx);
    }

    /// Saves whatever can be saved, except what already failed.
    pub(super) fn commit_all(&mut self, cx: &mut Context<Self>) {
        let targets = self.form.as_ref().map(Form::targets).unwrap_or_default();
        for target in targets {
            self.commit(&target, false, cx);
        }
    }

    /// Saves over what the message showed.
    fn retry(&mut self, target: &Target, cx: &mut Context<Self>) {
        let Some(place) = self.troubles.iter().position(|t| t.target == *target) else {
            return;
        };
        let trouble = self.troubles.remove(place);
        let Some(form) = &mut self.form else { return };
        match (target, trouble.change) {
            (Target::Chime, Change::Chime(edit)) => {
                if form.chime != edit.new {
                    self.toggle_chime(cx);
                }
            }
            (Target::NewOwner, _) => self.add_owner(cx),
            _ => {
                if matches!(trouble.kind, Kind::Changed) {
                    form.accept(target, cx);
                }
                self.commit(target, true, cx);
            }
        }
        cx.notify();
    }

    /// Puts the saved value back in the field that has the keyboard.
    pub(super) fn revert(
        &mut self,
        target: &Target,
        field: &Entity<Input>,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.form else { return };
        if matches!(self.troubles.iter().find(|t| t.target == *target), Some(t) if matches!(t.kind, Kind::Changed))
        {
            form.accept(target, cx);
        }
        let saved = form.saved_text(field);
        field.update(cx, |field, cx| field.set(saved, cx));
        if *target == Target::Editor {
            form.editor_explicit = !form.seen.editor.is_empty();
        }
        self.waiting.retain(|waiting| waiting.target != *target);
        self.commit(target, true, cx);
        cx.notify();
    }

    pub(super) fn toggle_chime(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        let old = form.chime;
        form.chime = !old;
        let change = Change::Chime(Edit { old, new: !old });
        self.enqueue(Target::Chime, change, cx);
    }

    /// The name stays in its field until it is saved.
    pub(super) fn add_owner(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.form.as_ref().and_then(|form| form.owner(cx)) else {
            return;
        };
        let change = Change::Owner(Entry::add(name, usize::MAX));
        self.enqueue(Target::NewOwner, change, cx);
    }

    pub(super) fn remove_owner(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        let name = form.owners.remove(row);
        let change = Change::Owner(Entry::remove(name.clone()));
        self.enqueue(Target::Owner(name.clone()), change, cx);
        self.undo = Some(Undo {
            name: name.clone(),
            item: Removed::Owner(name),
            row,
            at: row,
        });
    }

    pub(super) fn remove_shared(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        let at = saved_before(&form.shared[..row]);
        let shared = form.shared.remove(row);
        let saved = self.remove(&shared, at, Change::Shared, cx);
        if saved || !shared.empty(cx) {
            let name = shared.seen.as_ref().map(|seen| seen.id.clone());
            let name = name.unwrap_or_else(|| shared.name.read(cx).text().trim().to_owned());
            self.undo = Some(Undo {
                name: if name.is_empty() { SHARED.into() } else { name },
                item: Removed::Shared(shared),
                row,
                at,
            });
        }
    }

    pub(super) fn remove_sticker(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        let at = saved_before(&form.stickers[..row]);
        let sticker = form.remove_mark(row);
        let saved = self.remove(&sticker, at, Change::Sticker, cx);
        if saved || !sticker.empty(cx) {
            self.undo = Some(Undo {
                name: sticker.name(cx).to_owned(),
                item: Removed::Sticker(sticker),
                row,
                at,
            });
        }
    }

    /// Returns whether there was anything saved to remove.
    fn remove<R: Row>(
        &mut self,
        row: &R,
        at: usize,
        change: fn(Entry<R::Item>) -> Change,
        cx: &mut Context<Self>,
    ) -> bool {
        let target = row.target();
        // One that is being added has its saved value filled in when that is done.
        let adding = self.sending.as_ref().is_some_and(|s| s.target == target);
        let old = row.seen().cloned();
        let old = old.or_else(|| adding.then(|| row.value(cx)));
        if let Some(old) = old {
            let entry = Entry {
                at,
                ..Entry::remove(old)
            };
            self.enqueue(target, change(entry), cx);
            return true;
        }
        self.drop_trouble(&target);
        self.waiting.retain(|waiting| waiting.target != target);
        self.undo = None;
        cx.notify();
        false
    }

    /// Puts the last thing removed back where it was, with its ID and any text in it.
    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(Undo { item, row, at, .. }) = self.undo.take() else {
            return;
        };
        let Some(form) = &mut self.form else { return };
        let target = match &item {
            Removed::Owner(name) => Target::Owner(name.clone()),
            Removed::Shared(shared) => shared.target(),
            Removed::Sticker(sticker) => sticker.target(),
        };
        let unsent = self.waiting.iter().position(|w| w.target == target);
        let unsent = unsent.and_then(|place| self.waiting.remove(place));
        let back = unsent.is_none();
        let change = match item {
            Removed::Owner(name) => {
                form.owners.insert(row.min(form.owners.len()), name.clone());
                Some(Change::Owner(Entry::add(name, at)))
            }
            Removed::Shared(mut shared) => {
                let old = if back { shared.seen.take() } else { None };
                form.shared.insert(row.min(form.shared.len()), shared);
                old.map(|old| Change::Shared(Entry::add(old, at)))
            }
            Removed::Sticker(mut sticker) => {
                let old = if back { sticker.seen.take() } else { None };
                let row = row.min(form.stickers.len());
                form.stickers.insert(row, sticker);
                form.selected = row;
                old.map(|old| Change::Sticker(Entry::add(old, at)))
            }
        };
        if let Some(change) = change.filter(|_| back) {
            self.enqueue(target, change, cx);
        }
        cx.notify();
    }

    /// Sends the next change, or goes on with what waited for the last one.
    pub(super) fn pump(&mut self, cx: &mut Context<Self>) {
        if self.sending.is_some() || self.loading || !self.rpc.active() {
            return;
        }
        let Some(form) = &self.form else { return };
        let Some(next) = self.waiting.pop_front() else {
            if !self.accounts.saving {
                self.go_on(cx);
            }
            return;
        };
        let (view, change) = (form.base.clone(), next.change.clone());
        self.sending = Some(next);
        #[cfg(test)]
        if let Some(store) = self.store.clone() {
            let rpc = self.rpc.clone();
            cx.spawn(async move |this, cx| {
                let outcome = save_one(store, view, change).await;
                let _ = this.update(cx, |this, cx| {
                    if this.rpc.same_connection(&rpc) {
                        this.settle(outcome, cx)
                    }
                });
            })
            .detach();
            return;
        }
        self.rpc.dispatch(
            cx,
            |rpc| async move { Ok(save_one(rpc, view, change).await) },
            |this, outcome, cx| {
                this.settle(outcome.unwrap_or(Outcome::Unconfirmed(None)), cx);
            },
        );
    }

    fn settle(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        if let Some(sent) = self.sending.take() {
            self.finish(sent, outcome, cx);
        }
        self.pump(cx);
        cx.notify();
    }

    pub(super) fn finish(&mut self, sent: Sent, outcome: Outcome, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        let (view, kind) = match outcome {
            Outcome::Saved(restart, view) => {
                self.restart = restart.unwrap_or(self.restart);
                for next in &mut self.waiting {
                    if next.target == sent.target {
                        next.change.follow(&sent.change, &view);
                    }
                }
                form.landed(&sent, self.undo.as_mut(), &view, cx);
                (Some(view), None)
            }
            Outcome::Changed(view) => (Some(view), Some(Kind::Changed)),
            Outcome::Refused(reason) => (None, Some(Kind::Refused(reason))),
            Outcome::Unconfirmed(view) => (view, Some(Kind::Unconfirmed)),
        };
        let view = view.unwrap_or_else(|| form.base.clone());
        self.take_in(view, cx);
        let Some(kind) = kind else {
            if sent.change.removes().is_none() && self.waiting.is_empty() {
                self.say_saved(cx);
            }
            if matches!(sent.change, Change::Commands(_)) && self.page == Page::Agents {
                self.profiles(cx);
            }
            return;
        };
        if let Some(name) = sent.change.removes() {
            self.undo.take_if(|_| self.waiting.is_empty());
            let reason = match &kind {
                Kind::Refused(reason) => reason,
                _ => "",
            };
            self.message = not_removed(name, reason);
        } else if !self.waiting.iter().any(|w| w.target == sent.target) {
            self.troubles.push(Trouble {
                target: sent.target,
                change: sent.change,
                kind,
            });
        }
    }

    /// Shows the settings as they are saved, around whatever is typed and not saved.
    pub(super) fn take_in(&mut self, view: v1::SettingsView, cx: &mut Context<Self>) {
        self.restart = view.restart_required.unwrap_or(self.restart);
        match &mut self.form {
            Some(form) => form.adopt(view, &self.waiting, cx),
            None => self.form = Some(Form::new(view, cx)),
        }
        self.observe_fields(cx);
        self.watch_running(cx);
    }

    fn say_saved(&mut self, cx: &mut Context<Self>) {
        let now = std::time::Instant::now();
        self.saved = Some(now);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.saved == Some(now) {
                    this.saved = None;
                    cx.notify()
                }
            });
        })
        .detach();
    }

    /// Does what waited for the last save, which asks again about anything not saved.
    pub(super) fn go_on(&mut self, cx: &mut Context<Self>) {
        match self.after.take() {
            None => (),
            Some(After::Close) => {
                let (own, this) = (self.own, cx.weak_entity());
                cx.defer(move |cx| {
                    let _ = own.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.close(window, cx))
                    });
                });
            }
            Some(After::Main { quit }) => self.with_main(cx, move |main, window, cx| {
                if main.allow_close(quit, window, cx) {
                    if quit {
                        cx.quit()
                    } else {
                        window.remove_window()
                    }
                }
            }),
            Some(After::Swap) => {
                if let Some(id) = self.swap.take() {
                    self.with_main(cx, move |main, window, cx| main.swap(id, window, cx));
                }
            }
            Some(After::Restart) => {
                if self.troubles.is_empty() {
                    self.restart(cx)
                }
            }
        }
    }

    pub(super) fn troubled(&self, target: &Target) -> bool {
        self.troubles.iter().any(|t| t.target == *target)
    }

    /// Why this item is not saved, with a key to try again.
    pub(super) fn trouble(&self, target: &Target, cx: &mut Context<Self>) -> Option<Div> {
        let trouble = self.troubles.iter().find(|t| t.target == *target)?;
        let text = match &trouble.kind {
            Kind::Refused(reason) => not_saved(reason),
            Kind::Unconfirmed => UNCONFIRMED.into(),
            Kind::Changed => match self.form.as_ref()?.elsewhere(target) {
                Some(value) => changed_elsewhere(&value),
                None => REMOVED_ELSEWHERE.into(),
            },
        };
        let target = target.clone();
        Some(
            row()
                .flex_none()
                .flex_wrap()
                .py(units(6.))
                .gap(units(14.))
                .child(warning(text).flex_1().min_w(units(180.)))
                .child(
                    Control::button("save-again", SAVE_AGAIN, Button::Neutral)
                        .size(ui::KeySize::Small)
                        .on_activate(cx.listener(move |this, _, _, cx| this.retry(&target, cx)))
                        .reveal(self.scroll()),
                ),
        )
    }
}
