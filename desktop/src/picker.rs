use crate::{machine::Machine, session::Rpc, strings};
use qrouton_rpc::v1::{
    self, picker_service_client::PickerServiceClient,
    repository_service_client::RepositoryServiceClient,
};
use tonic::Status;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picker {
    pub slug: String,
    pub request: String,
}

fn same_release(client: &str, daemon: &str) -> bool {
    client == daemon
        && !matches!(client.trim(), "" | "dev" | "unknown" | "(devel)")
        && !client.starts_with("dev-")
}

/// Refuses a daemon that may not check the summary before it replaces the agent.
pub(crate) fn check_release(client: &str, daemon: &str, on: &Machine) -> Result<(), Status> {
    if same_release(client, daemon) {
        return Ok(());
    }
    Err(Status::failed_precondition(strings::guided_mismatch(
        on.host(),
    )))
}
impl Picker {
    pub fn pending(chrome: &v1::ChromeFields) -> Option<Self> {
        (chrome.picker && !chrome.picker_id.is_empty() && !chrome.slug.is_empty()).then(|| Self {
            slug: chrome.slug.clone(),
            request: chrome.picker_id.clone(),
        })
    }

    pub fn matches(&self, chrome: &v1::ChromeFields) -> bool {
        self.slug == chrome.slug
            && (self.request.is_empty() || Self::pending(chrome).as_ref() == Some(self))
    }

    pub async fn load(&self, rpc: &Rpc) -> Result<v1::PickerFields, Status> {
        PickerServiceClient::new(rpc.channel.clone())
            .load(rpc.identity.request(v1::PickerServiceLoadRequest {
                slug: self.slug.clone(),
            }))
            .await?
            .into_inner()
            .fields
            .ok_or_else(|| Status::data_loss("Missing repository list"))
    }

    pub async fn cancel(self, rpc: Rpc) -> Result<(), Status> {
        PickerServiceClient::new(rpc.channel)
            .cancel(rpc.identity.request(v1::PickerServiceCancelRequest {
                slug: self.slug,
                request_id: self.request,
                guided: false,
            }))
            .await?;
        Ok(())
    }

    pub async fn confirm(self, rpc: Rpc, input: v1::PickerInput) -> Result<(), Status> {
        if !self.request.is_empty() {
            check_release(
                crate::session::DESKTOP.build,
                &rpc.identity.build,
                &rpc.machine,
            )?;
        }
        check_picks(&rpc, &input.repos).await?;
        if !rpc.active() {
            return Err(Status::unavailable("Reconnect before adding repositories."));
        }
        PickerServiceClient::new(rpc.channel)
            .confirm(rpc.identity.request(v1::PickerServiceConfirmRequest {
                slug: self.slug,
                request_id: self.request,
                input: Some(input),
                ..Default::default()
            }))
            .await?;
        Ok(())
    }
}

pub(crate) async fn check_picks(rpc: &Rpc, picks: &[v1::RepoPick]) -> Result<(), Status> {
    if !picks.is_empty() {
        let selections = RepositoryServiceClient::new(rpc.channel.clone())
            .select(rpc.identity.request(v1::RepositoryServiceSelectRequest {
                picks: picks.to_vec(),
            }))
            .await?
            .into_inner()
            .selections;
        if selections.len() != picks.len() {
            return Err(Status::failed_precondition(
                "A repository is no longer available. Refresh and check your selection.",
            ));
        }
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Repositories {
    pub available: Vec<v1::Repository>,
    pub held: Vec<v1::HeldRepo>,
    pub input: v1::PickerInput,
    pub excluded: std::collections::BTreeSet<String>,
    pub refreshing: bool,
    pub refresh_error: String,
    pub generation: i32,
}

pub(crate) fn id(repo: &v1::Repository) -> String {
    format!("{}/{}", repo.org, repo.name)
}

impl Repositories {
    pub fn refresh(&mut self, update: &v1::RepositoryRefresh) {
        if update.generation < self.generation {
            return;
        }
        if update.generation > self.generation {
            self.generation = update.generation;
            self.refresh_error.clear();
        }
        if !update.error.is_empty() {
            self.refresh_error = update.error.clone();
        }
        self.refreshing = update.state != "complete";
        if !self.refreshing {
            self.available = update.repos.clone();
        }
    }

    pub fn loaded(&mut self, held: Vec<v1::HeldRepo>) {
        self.input
            .repos
            .retain(|p| !held.iter().any(|r| r.id == p.id));
        self.input
            .upgrades
            .retain(|id| held.iter().any(|r| &r.id == id && r.role == "reference"));
        self.held = held;
    }

    pub fn owners(&self) -> std::collections::BTreeSet<&str> {
        self.available.iter().map(|r| r.org.as_str()).collect()
    }

    pub fn candidates(&self, query: &str, include_picks: bool) -> Vec<String> {
        let q = query.trim().to_lowercase();
        self.available
            .iter()
            .filter(|repo| !self.excluded.contains(&repo.org))
            .map(id)
            .filter(|id| {
                include_picks || !q.is_empty() || !self.input.repos.iter().any(|p| &p.id == id)
            })
            .filter(|id| q.is_empty() || id.to_lowercase().contains(&q))
            .collect()
    }

    pub fn display_name<'a>(&self, target: &'a str) -> &'a str {
        let name = target.rsplit('/').next().unwrap_or(target);
        if self
            .available
            .iter()
            .any(|r| r.name == name && id(r) != target)
            || self
                .input
                .repos
                .iter()
                .map(|p| &p.id)
                .chain(self.held.iter().map(|p| &p.id))
                .any(|id| id != target && id.rsplit('/').next() == Some(name))
        {
            target
        } else {
            name
        }
    }

    pub fn toggle(&mut self, id: String) {
        if let Some(i) = self.input.repos.iter().position(|p| p.id == id) {
            self.input.repos.remove(i);
        } else if !self.held.iter().any(|r| r.id == id) {
            self.input.repos.push(v1::RepoPick {
                id,
                role: "editing".into(),
                base: String::new(),
            });
        }
    }

    pub fn flip(&mut self, id: &str) {
        if let Some(pick) = self.input.repos.iter_mut().find(|p| p.id == id) {
            pick.role = if pick.role == "editing" {
                "reference"
            } else {
                "editing"
            }
            .into();
        } else if self
            .held
            .iter()
            .any(|r| r.id == id && r.role == "reference")
        {
            if let Some(i) = self.input.upgrades.iter().position(|r| r == id) {
                self.input.upgrades.remove(i);
            } else {
                self.input.upgrades.push(id.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_or_expired_picker_cannot_answer_a_different_escalation_or_plain_add() {
        let mut chrome = v1::ChromeFields {
            slug: "work".into(),
            picker: true,
            picker_id: "one".into(),
            ..Default::default()
        };
        let p = Picker::pending(&chrome).unwrap();
        assert!(p.matches(&chrome));
        chrome.slug = "other".into();
        assert!(!p.matches(&chrome));
        chrome.slug = "work".into();
        chrome.picker_id = "two".into();
        assert!(!p.matches(&chrome));
        chrome.picker_id.clear();
        assert!(Picker::pending(&chrome).is_none());
    }

    #[test]
    fn partial_add_retry_does_not_repeat_kept_checkouts_or_upgrades() {
        let mut list = Repositories::default();
        list.loaded(vec![v1::HeldRepo {
            id: "a/b".into(),
            role: "reference".into(),
            ..Default::default()
        }]);
        list.flip("a/b");
        list.toggle("a/c".into());
        list.toggle("a/d".into());
        list.flip("a/d");
        assert_eq!(list.input.upgrades, ["a/b"]);
        list.loaded(
            ["a/b", "a/c"]
                .into_iter()
                .map(|id| v1::HeldRepo {
                    id: id.into(),
                    role: "editing".into(),
                    ..Default::default()
                })
                .collect(),
        );
        assert_eq!(
            list.input.repos,
            [v1::RepoPick {
                id: "a/d".into(),
                role: "reference".into(),
                base: String::new()
            }]
        );
        assert!(list.input.upgrades.is_empty());
    }
}

#[test]
fn old_refresh_must_not_erase_a_selected_base_or_replace_the_current_cache() {
    let mut list = Repositories::default();
    let repo = v1::Repository {
        org: "team".into(),
        name: "app".into(),
        ..Default::default()
    };
    list.refresh(&v1::RepositoryRefresh {
        generation: 2,
        state: "complete".into(),
        repos: vec![repo],
        ..Default::default()
    });
    list.toggle("team/app".into());
    list.input.repos[0].base = "release".into();
    list.refresh(&v1::RepositoryRefresh {
        generation: 1,
        state: "complete".into(),
        ..Default::default()
    });
    assert_eq!(list.candidates("APP", false), ["team/app"]);
    assert_eq!(list.input.repos[0].base, "release");
}

#[test]
fn guided_handoff_refuses_a_mismatched_daemon_or_an_unknown_build() {
    for build in ["", "dev", "dev-abc", "(devel)", "unknown"] {
        assert!(!same_release(build, build));
    }
    assert!(!same_release("1.2.3", "1.2.4"));
    assert!(same_release("1.2.3", "1.2.3"));
}

#[test]
fn organisation_filters_do_not_hide_picked_state_or_merge_same_named_repositories() {
    let mut list = Repositories::default();
    for org in ["one", "two"] {
        list.available.push(v1::Repository {
            org: org.into(),
            name: "api".into(),
            ..Default::default()
        });
    }
    list.toggle("one/api".into());
    list.input.repos[0].base = "stable".into();
    list.flip("one/api");
    assert_eq!(list.display_name("one/api"), "one/api");
    list.excluded.insert("one".into());
    assert_eq!(list.candidates("API", false), ["two/api"]);
    list.excluded.clear();
    assert_eq!(list.candidates("", false), ["two/api"]);
    assert_eq!(list.candidates("", true), ["one/api", "two/api"]);
    assert_eq!(list.input.repos[0].base, "stable");
    assert_eq!(list.input.repos[0].role, "reference");
}
