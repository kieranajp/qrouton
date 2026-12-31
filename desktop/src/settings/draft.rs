use super::*;
use agents::{json, parse};

/// The single values as the user last saw them saved.
pub(super) struct Seen {
    pub editor: String,
    pub root: String,
    pub thoughts: String,
}

impl Seen {
    pub fn new(view: &v1::SettingsView) -> Self {
        Self {
            editor: view.editor.clone(),
            root: view.root.clone(),
            thoughts: default_root(view).to_owned(),
        }
    }
}

fn default_root(view: &v1::SettingsView) -> &str {
    view.thoughts.as_ref().map_or("", |t| &t.default_root)
}

fn roots(view: &v1::SettingsView) -> &[v1::ThoughtsRow] {
    view.thoughts.as_ref().map_or(&[], |t| &t.roots)
}

pub(super) enum Draft {
    Same,
    /// It cannot be saved as it is.
    Unfinished,
    Ready(Change),
}

impl Row for Shared {
    type Item = v1::ThoughtsRow;
    fn new(row: v1::ThoughtsRow, cx: &mut App) -> Self {
        Self {
            missing_path: row.missing.then(|| row.path.clone()),
            editing: row.id.is_empty(),
            name: text(NAME, row.id.clone(), cx),
            path: text(SHARED, row.path.clone(), cx),
            orgs: text(ORGS, row.orgs.clone(), cx),
            seen: (!row.id.is_empty()).then_some(row),
        }
    }
    fn target(&self) -> Target {
        Target::Shared(self.name.entity_id())
    }
    fn value(&self, cx: &App) -> v1::ThoughtsRow {
        let get = |field: &Entity<Input>| field.read(cx).text().trim().to_owned();
        v1::ThoughtsRow {
            id: get(&self.name),
            orgs: get(&self.orgs),
            path: get(&self.path),
            missing: false,
        }
    }
    fn set(&mut self, row: &v1::ThoughtsRow, cx: &mut App) {
        for (field, value) in [
            (&self.name, &row.id),
            (&self.orgs, &row.orgs),
            (&self.path, &row.path),
        ] {
            field.update(cx, |field, cx| field.set(value.clone(), cx));
        }
        self.missing_path = row.missing.then(|| row.path.clone());
    }
    fn seen(&self) -> Option<&v1::ThoughtsRow> {
        self.seen.as_ref()
    }
    fn see(&mut self, row: Option<v1::ThoughtsRow>) {
        self.seen = row;
    }
    fn empty(&self, cx: &App) -> bool {
        self.value(cx) == Default::default()
    }
}

impl Row for Sticker {
    type Item = v1::Sticker;
    fn new(row: v1::Sticker, cx: &mut App) -> Self {
        let label = row.label.clone();
        Self {
            id: row.id.clone(),
            label: cx.new(|cx| Input::setting(strings::MEANING, label, cx).hint(WHAT_IT_MEANS)),
            symbol: row.symbol.clone(),
            colour: row.colour.clone(),
            seen: (!row.label.is_empty()).then_some(row),
        }
    }
    fn target(&self) -> Target {
        Target::Sticker(self.label.entity_id())
    }
    fn value(&self, cx: &App) -> v1::Sticker {
        v1::Sticker {
            id: self.id.clone(),
            label: self.label.read(cx).text().trim().to_owned(),
            symbol: self.symbol.clone(),
            colour: self.colour.clone(),
        }
    }
    fn set(&mut self, row: &v1::Sticker, cx: &mut App) {
        self.label
            .update(cx, |field, cx| field.set(row.label.clone(), cx));
        self.symbol = row.symbol.clone();
        self.colour = row.colour.clone();
    }
    fn seen(&self) -> Option<&v1::Sticker> {
        self.seen.as_ref()
    }
    fn see(&mut self, row: Option<v1::Sticker>) {
        if let Some(row) = &row {
            self.id = row.id.clone();
        }
        self.seen = row;
    }
    fn empty(&self, cx: &App) -> bool {
        self.label.read(cx).text().trim().is_empty()
    }
}

impl Form {
    /// Every item that has a field, in the order they save.
    pub(super) fn targets(&self) -> Vec<Target> {
        let mut targets: Vec<_> = self.fields().map(|(target, _)| target).collect();
        targets.dedup();
        targets
    }

    pub(super) fn fields(&self) -> impl Iterator<Item = (Target, &Entity<Input>)> {
        let single = [
            (Target::Editor, &self.editor),
            (Target::Root, &self.root),
            (Target::Thoughts, &self.thoughts),
            (Target::Json, &self.commands.raw),
            (Target::NewOwner, &self.new_owner),
        ];
        let commands = self.commands.fields.iter();
        let shared = self.shared.iter();
        single
            .into_iter()
            .chain(commands.map(|(id, field)| (Target::Command(id.clone()), field)))
            .chain(shared.flat_map(|row| {
                [&row.name, &row.orgs, &row.path].map(|field| (row.target(), field))
            }))
            .chain(self.stickers.iter().map(|row| (row.target(), &row.label)))
    }

    fn shared_row(&self, target: &Target) -> Option<&Shared> {
        self.shared.iter().find(|row| row.target() == *target)
    }

    fn sticker_row(&self, target: &Target) -> Option<(usize, &Sticker)> {
        let mut rows = self.stickers.iter().enumerate();
        rows.find(|(_, row)| row.target() == *target)
    }

    fn differs(&self, target: &Target, cx: &App) -> bool {
        let get = |field: &Entity<Input>| field.read(cx).text().to_owned();
        match target {
            Target::Editor => !save::same_command(&get(&self.editor), &self.seen.editor),
            Target::Root => !save::same_path(&get(&self.root), &self.seen.root),
            Target::Thoughts => !save::same_path(&get(&self.thoughts), &self.seen.thoughts),
            Target::Json => self.commands.raw_dirty(cx),
            Target::Command(id) => self.commands.dirty(id, cx),
            Target::NewOwner => !get(&self.new_owner).trim().is_empty(),
            Target::Shared(_) => self.shared_row(target).is_some_and(|row| row.dirty(cx)),
            Target::Sticker(_) => self
                .sticker_row(target)
                .is_some_and(|(_, row)| row.dirty(cx)),
            Target::Chime | Target::Owner(_) => false,
        }
    }

    /// What saving this item would send, unless it is not complete.
    pub(super) fn change(&self, target: &Target, cx: &App) -> Option<Change> {
        let mut fields = self.fields().filter(|(other, _)| other == target);
        if fields.any(|(_, field)| field.read(cx).composing()) {
            return None;
        }
        let edit = |field: &Entity<Input>, old: &String| Edit {
            old: old.clone(),
            new: field.read(cx).text().trim().to_owned(),
        };
        let place = usize::MAX;
        Some(match target {
            Target::Editor if self.editor_invalid(cx) => return None,
            Target::Editor => Change::Editor(edit(&self.editor, &self.seen.editor)),
            Target::Root => Change::Root(edit(&self.root, &self.seen.root)),
            Target::Thoughts => Change::Thoughts(edit(&self.thoughts, &self.seen.thoughts)),
            Target::Json => Change::Commands(self.commands.raw_edit(cx)?),
            Target::Command(id) => Change::Commands(self.commands.edit(id, cx)?),
            Target::Shared(_) => {
                let row = self.shared_row(target).filter(|row| !row.invalid(cx))?;
                Change::Shared(Entry {
                    old: row.seen.clone(),
                    new: Some(row.value(cx)),
                    at: place,
                })
            }
            Target::Sticker(_) => {
                let (index, row) = self.sticker_row(target)?;
                if row.empty(cx) || self.invalid_mark(index, cx) {
                    return None;
                }
                Change::Sticker(Entry {
                    old: row.seen.clone(),
                    new: Some(row.value(cx)),
                    at: place,
                })
            }
            // Only its key adds an owner.
            Target::NewOwner | Target::Chime | Target::Owner(_) => return None,
        })
    }

    pub(super) fn draft(&self, target: &Target, cx: &App) -> Draft {
        if !self.differs(target, cx) {
            return Draft::Same;
        }
        match self.change(target, cx) {
            Some(change) => Draft::Ready(change),
            None => Draft::Unfinished,
        }
    }

    /// What is typed or chosen, and not saved.
    pub(super) fn unsaved(&self, cx: &App) -> Vec<(Target, String)> {
        let targets = self.targets().into_iter();
        targets
            .filter(|target| self.differs(target, cx))
            .map(|target| {
                let mut said = String::new();
                for (other, field) in self.fields() {
                    if other == target {
                        said += field.read(cx).text();
                        said.push('\n');
                    }
                }
                if let Some((_, row)) = self.sticker_row(&target) {
                    said += &format!("{} {}", row.symbol, row.colour);
                }
                (target, said)
            })
            .collect()
    }

    /// The saved text of a field, which is none for a new item.
    pub(super) fn saved_text(&self, field: &Entity<Input>) -> String {
        for row in &self.shared {
            let seen = row.seen.clone().unwrap_or_default();
            for (own, text) in [
                (&row.name, seen.id),
                (&row.orgs, seen.orgs),
                (&row.path, seen.path),
            ] {
                if own == field {
                    return text;
                }
            }
        }
        if let Some(row) = self.stickers.iter().find(|row| row.label == *field) {
            return row.seen.clone().unwrap_or_default().label;
        }
        let commands = &self.commands;
        if let Some((id, _)) = commands.fields.iter().find(|(_, own)| own == field) {
            return commands.seen_text(id);
        }
        [
            (&self.editor, &self.seen.editor),
            (&self.root, &self.seen.root),
            (&self.thoughts, &self.seen.thoughts),
            (&commands.raw, &commands.raw_seen),
        ]
        .into_iter()
        .find(|(own, _)| *own == field)
        .map(|(_, text)| text.clone())
        .unwrap_or_default()
    }

    /// What another window saved for this item, or nothing if it is gone.
    pub(super) fn elsewhere(&self, target: &Target) -> Option<String> {
        let view = &self.base;
        Some(match target {
            Target::Editor if view.editor.is_empty() => EDITORS[0].0.into(),
            Target::Editor => view.editor.clone(),
            Target::Root => view.root.clone(),
            Target::Thoughts if default_root(view).is_empty() => {
                view.thoughts.clone().unwrap_or_default().derived
            }
            Target::Thoughts => default_root(view).into(),
            Target::Command(id) => match parse(&view.launch).ok()?.get(id) {
                Some(args) => agents::joined(args),
                None => DEFAULT.into(),
            },
            Target::Shared(_) => {
                let row = self.shared_row(target)?.seen.as_ref()?;
                let row = roots(view).iter().find(|other| other.is(row))?;
                format!("{}, {}, {}", row.id, row.orgs, row.path)
            }
            Target::Sticker(_) => {
                let row = self.sticker_row(target)?.1.seen.as_ref()?;
                let row = view.stickers.iter().find(|other| other.is(row))?;
                format!("{}, {}, {}", row.label, row.colour, row.symbol)
            }
            _ => String::new(),
        })
    }

    /// Takes what is saved now as the value the user has seen, and keeps what is typed.
    pub(super) fn accept(&mut self, target: &Target, cx: &mut App) {
        let view = &self.base;
        match target {
            Target::Editor => self.seen.editor = view.editor.clone(),
            Target::Root => self.seen.root = view.root.clone(),
            Target::Thoughts => self.seen.thoughts = default_root(view).into(),
            Target::Json => self.commands.accept_raw(&view.launch, cx),
            Target::Command(id) => self.commands.accept(id, &view.launch),
            Target::Shared(_) => {
                let rows = self.shared.iter_mut();
                for row in rows.filter(|row| row.target() == *target) {
                    let seen = row.seen.take();
                    row.seen =
                        seen.and_then(|seen| roots(view).iter().find(|r| r.is(&seen)).cloned());
                }
            }
            Target::Sticker(_) => {
                let rows = self.stickers.iter_mut();
                for row in rows.filter(|row| row.target() == *target) {
                    let seen = row.seen.take();
                    row.seen =
                        seen.and_then(|seen| view.stickers.iter().find(|r| r.is(&seen)).cloned());
                }
            }
            Target::Chime | Target::NewOwner | Target::Owner(_) => (),
        }
    }

    /// Takes in the settings as they are saved. Whatever is typed or on its way stays.
    pub(super) fn adopt(
        &mut self,
        mut view: v1::SettingsView,
        waiting: &std::collections::VecDeque<Sent>,
        cx: &mut App,
    ) {
        distinct_runners(&mut view);
        let mut shown = input_from(&view);
        for next in waiting {
            if matches!(next.change, Change::Chime(_))
                || matches!(next.change, Change::Owner(_)) && next.target != Target::NewOwner
            {
                next.change.apply(&mut shown);
            }
        }
        self.chime = shown.chime;
        self.owners = shown.orgs;

        let single = [
            (&self.editor, &mut self.seen.editor, view.editor.as_str()),
            (&self.root, &mut self.seen.root, view.root.as_str()),
            (&self.thoughts, &mut self.seen.thoughts, default_root(&view)),
        ];
        for (index, (field, seen, fresh)) in single.into_iter().enumerate() {
            let same = if index == 0 {
                save::same_command
            } else {
                save::same_path
            };
            let clean = same(field.read(cx).text(), seen);
            if clean && seen != fresh {
                field.update(cx, |field, cx| field.set(fresh.into(), cx));
                if index == 0 {
                    self.editor_explicit = !fresh.is_empty();
                }
            }
            if clean || same(seen, fresh) {
                *seen = fresh.into();
            }
        }
        self.commands.adopt(&view, cx);

        let selected = self.stickers.get(self.selected).map(Row::target);
        let queued = |target: &Target| waiting.iter().any(|next| next.target == *target);
        save::adopt_rows(
            &mut self.shared,
            roots(&view),
            queued,
            |item| {
                waiting.iter().any(|next| {
                    matches!(&next.change, Change::Shared(Entry { old: Some(old), new: None, .. }) if old.is(item))
                })
            },
            cx,
        );
        save::adopt_rows(
            &mut self.stickers,
            &view.stickers,
            queued,
            |item| {
                waiting.iter().any(|next| {
                    matches!(&next.change, Change::Sticker(Entry { old: Some(old), new: None, .. }) if old.is(item))
                })
            },
            cx,
        );
        let mut rows = self.stickers.iter();
        self.selected = rows
            .position(|row| Some(row.target()) == selected)
            .unwrap_or(self.selected.min(self.stickers.len().saturating_sub(1)));
        self.base = view;
    }
}

/// Runner legends may repeat the provider for each named profile.
pub(super) fn distinct_runners(view: &mut v1::SettingsView) {
    let mut seen = std::collections::HashSet::new();
    view.runners.retain(|r| seen.insert(r.id.clone()));
}

impl Commands {
    fn typed(&self, id: &str, cx: &App) -> Result<Option<Vec<String>>, ()> {
        match self.fields.iter().find(|(own, _)| own == id) {
            Some((_, field)) => Self::args(field, cx),
            None => Ok(None),
        }
    }

    fn dirty(&self, id: &str, cx: &App) -> bool {
        !self.advanced && self.typed(id, cx).as_ref() != Ok(&self.seen.get(id).cloned())
    }

    fn edit(&self, id: &str, cx: &App) -> Option<Edit<Overrides>> {
        let only = |args: Option<Vec<String>>| args.map(|args| (id.to_owned(), args));
        Some(Edit {
            old: only(self.seen.get(id).cloned()).into_iter().collect(),
            new: only(self.typed(id, cx).ok()?).into_iter().collect(),
        })
    }

    fn raw_dirty(&self, cx: &App) -> bool {
        parse(self.raw.read(cx).text()) != parse(&self.raw_seen)
    }

    fn raw_edit(&self, cx: &App) -> Option<Edit<Overrides>> {
        Some(Edit {
            old: parse(&self.raw_seen).unwrap_or_default(),
            new: parse(self.raw.read(cx).text()).ok()?,
        })
    }

    fn seen_text(&self, id: &str) -> String {
        let args = self.seen.get(id);
        args.map(|args| agents::joined(args)).unwrap_or_default()
    }

    fn see(&mut self, id: &str, args: Option<&Vec<String>>) {
        match args {
            Some(args) => _ = self.seen.insert(id.into(), args.clone()),
            None => _ = self.seen.remove(id),
        }
    }

    fn accept(&mut self, id: &str, launch: &str) {
        let stored = parse(launch).unwrap_or_default();
        self.see(id, stored.get(id));
    }

    /// Brings into the box what another window saved for runners the user left alone. Missing
    /// ones would otherwise be saved as removed.
    fn accept_raw(&mut self, launch: &str, cx: &mut App) {
        let (Ok(typed), Ok(stored)) = (parse(self.raw.read(cx).text()), parse(launch)) else {
            return;
        };
        let seen = parse(&self.raw_seen).unwrap_or_default();
        let mut merged = typed.clone();
        for id in seen.keys().chain(stored.keys()) {
            if typed.get(id) == seen.get(id) {
                match stored.get(id) {
                    Some(args) => _ = merged.insert(id.clone(), args.clone()),
                    None => _ = merged.remove(id),
                }
            }
        }
        if merged != typed {
            self.raw
                .update(cx, |field, cx| field.set(json(&merged), cx));
        }
        self.raw_seen = launch.into();
    }

    pub(super) fn landed(&mut self, target: &Target, new: &Overrides) {
        match target {
            Target::Command(id) => self.see(id, new.get(id)),
            _ => self.raw_seen = json(new),
        }
    }

    fn adopt(&mut self, view: &v1::SettingsView, cx: &mut App) {
        let fresh = parse(&view.launch).unwrap_or_default();
        let clean = !self.raw_dirty(cx);
        if clean && self.raw_seen != view.launch {
            self.raw
                .update(cx, |field, cx| field.set(view.launch.clone(), cx));
        }
        if clean || parse(&self.raw_seen).as_ref() == Ok(&fresh) {
            self.raw_seen = view.launch.clone();
        }
        let typed = |runner: &v1::RunnerLegend| self.dirty(&runner.id, cx);
        let typed: Vec<_> = view.runners.iter().map(typed).collect();
        let mut before = std::mem::take(&mut self.fields);
        let mut seen = fresh.clone();
        for (runner, typed) in view.runners.iter().zip(typed) {
            let id = &runner.id;
            let field = match before.iter().position(|(own, _)| own == id) {
                Some(place) => before.remove(place).1,
                None => Self::field(runner, cx),
            };
            if typed {
                match self.seen.get(id) {
                    Some(args) => _ = seen.insert(id.clone(), args.clone()),
                    None => _ = seen.remove(id),
                }
            } else {
                let text = fresh.get(id).map(|args| agents::joined(args));
                field.update(cx, |field, cx| field.set(text.unwrap_or_default(), cx));
            }
            self.fields.push((id.clone(), field));
        }
        self.seen = seen;
    }
}
