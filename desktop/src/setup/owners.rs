use qrouton_rpc::v1::FirstRunAccount;
use std::collections::HashMap;

pub(super) struct Owner {
    pub name: String,
    pub repositories: Option<i32>,
    pub on: bool,
}

/// Whose repositories to list, once GitHub has said which accounts there are.
#[derive(Default)]
pub(super) struct Owners {
    accounts: Option<Vec<FirstRunAccount>>,
    /// What was chosen before the accounts were known.
    saved: Vec<String>,
    added: Vec<String>,
    /// What the user turned on or off, by lowercase name.
    chosen: HashMap<String, bool>,
}

fn has(list: &[String], name: &str) -> bool {
    list.iter().any(|other| other.eq_ignore_ascii_case(name))
}

impl Owners {
    /// Takes the accounts, and what the text field held if it was showing until now.
    pub fn found(&mut self, accounts: Vec<FirstRunAccount>, typed: Vec<String>) {
        if self.accounts.is_none() {
            for (name, on) in &mut self.chosen {
                *on = has(&typed, name);
            }
            self.saved = typed;
        }
        self.accounts = Some(accounts);
    }

    /// Forgets the accounts, and returns what the text field should hold instead.
    pub fn lost(&mut self) -> Option<Vec<String>> {
        let names = self.names()?;
        self.accounts = None;
        Some(names)
    }

    pub fn rows(&self) -> Option<Vec<Owner>> {
        let accounts = self.accounts.as_ref()?;
        let mut rows: Vec<_> = accounts
            .iter()
            .map(|a| self.row(&a.name, Some(a.repositories)))
            .collect();
        for name in self.saved.iter().chain(&self.added) {
            if !rows.iter().any(|row| row.name.eq_ignore_ascii_case(name)) {
                rows.push(self.row(name, None));
            }
        }
        Some(rows)
    }

    fn row(&self, name: &str, repositories: Option<i32>) -> Owner {
        let chosen = self.chosen.get(&name.to_lowercase()).copied();
        Owner {
            name: name.to_owned(),
            repositories,
            on: chosen.unwrap_or_else(|| self.saved.is_empty() || has(&self.saved, name)),
        }
    }

    pub fn names(&self) -> Option<Vec<String>> {
        let rows = self.rows()?;
        Some(rows.into_iter().filter(|r| r.on).map(|r| r.name).collect())
    }

    pub fn choose(&mut self, name: &str, on: bool) {
        self.chosen.insert(name.to_lowercase(), on);
    }

    pub fn add(&mut self, names: Vec<String>) {
        for name in names {
            self.choose(&name, true);
            if !has(&self.added, &name) {
                self.added.push(name);
            }
        }
    }

    pub fn picture(&self) -> Vec<(String, String)> {
        let rows = self.rows().unwrap_or_default();
        let on: Vec<_> = rows
            .iter()
            .filter(|row| row.on)
            .map(|row| {
                let account = self.accounts.iter().flatten().find(|a| a.name == row.name);
                (&*row.name, account.map_or(&[][..], |a| &a.names))
            })
            .collect();
        super::stack::share(&on)
    }
}
