use super::*;
use crate::field::FieldKind;
use qrouton_rpc::v1::assembly_service_client::AssemblyServiceClient;

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Source {
    #[default]
    Name,
    Linear,
    GitHub,
}

/// A longer menu has a search box.
const MENU_WITHOUT_SEARCH: usize = 12;

fn positive_number(input: &str) -> bool {
    !input.is_empty() && !input.starts_with('0') && input.bytes().all(|c| c.is_ascii_digit())
}

impl Source {
    pub fn resolve(self, input: &str, repo: Option<&str>) -> Result<String, &'static str> {
        let text = input.trim();
        if text.starts_with("https://") || text.starts_with("http://") {
            return Ok(text.to_owned());
        }
        if self != Self::GitHub
            && let Some((team, n)) = text.split_once('-')
            && team.starts_with(|c: char| c.is_ascii_alphabetic())
            && team.bytes().all(|c| c.is_ascii_alphanumeric())
            && positive_number(n)
        {
            return Ok(format!(
                "https://linear.app/issue/{}",
                text.to_ascii_uppercase()
            ));
        }
        if self == Self::Linear {
            return Err("Use a Linear number like PAY-212.");
        }
        let (owner, n) = text.split_once('#').unwrap_or(("", text));
        if !positive_number(n) {
            return Err("Enter a GitHub issue number.");
        }
        let id = if owner.is_empty() {
            repo.ok_or("Choose a GitHub repository first.")?
        } else {
            owner
        };
        if !id.contains('/') {
            return Err("Use owner/repo#123.");
        }
        Ok(format!("https://github.com/{id}/issues/{n}"))
    }
}

fn repository<'a>(explicit: Option<&'a str>, selected: &'a [v1::RepoPick]) -> Option<&'a str> {
    explicit.or_else(|| match selected {
        [one] => Some(one.id.as_str()),
        _ => None,
    })
}

impl Dialog {
    pub(super) fn choose_source(&mut self, source: Source, cx: &mut Context<Self>) {
        self.source = source;
        self.menu.take_if(|menu| matches!(menu, Menu::Issue(_)));
        self.error.clear();
        let label = match source {
            Source::Name => strings::SESSION_NAME,
            Source::Linear => strings::LINEAR_EXAMPLE,
            Source::GitHub => strings::GITHUB_EXAMPLE,
        };
        self.name.update(cx, |input, cx| {
            input.field.kind = if source == Source::Name {
                FieldKind::Name
            } else {
                FieldKind::Ticket
            };
            input.set_label(label, cx);
        });
        self.focus = Some(self.name.read(cx).focus.clone());
    }

    pub(super) fn issue_repo(&self) -> Option<&str> {
        repository(self.github.as_deref(), &self.repos.input.repos)
    }

    /// Opens the menu of repositories. `origin` gets the keyboard back if nothing is chosen.
    pub(super) fn choose_issue_repo(&mut self, origin: FocusHandle, cx: &mut Context<Self>) {
        self.issue_search
            .update(cx, |field, cx| field.set(String::new(), cx));
        self.open_menu(Menu::Issue(origin));
        if self.repos.available.is_empty() {
            self.focus = None;
        } else if self.searches_issues() {
            self.focus = Some(self.issue_search.read(cx).focus.clone());
        }
    }

    pub(super) fn searches_issues(&self) -> bool {
        self.repos.available.len() > MENU_WITHOUT_SEARCH
    }

    /// The session's own repositories, then the rest by name.
    pub(super) fn issue_repos(&self, cx: &gpui::App) -> Vec<String> {
        let picks = self.repos.input.repos.iter().map(|pick| pick.id.clone());
        let mut ids: Vec<_> = picks.collect();
        let chosen = ids.len();
        for id in self.repos.available.iter().map(crate::picker::id) {
            if !ids[..chosen].contains(&id) {
                ids.push(id);
            }
        }
        ids[chosen..].sort_unstable();
        if self.searches_issues() {
            let query = self.issue_search.read(cx).text().trim().to_lowercase();
            ids.retain(|id| id.to_lowercase().contains(&query));
        }
        ids
    }

    pub(super) fn choose_issue(&mut self, id: String, cx: &gpui::App) {
        self.error.clear();
        self.github = Some(id);
        self.menu = None;
        self.focus = Some(self.name.read(cx).focus.clone());
    }

    pub(super) fn fetch(&mut self, ticket: String, cx: &mut Context<Self>) {
        self.error.clear();
        self.choose_source(Source::Name, cx);
        self.ticket_error.clear();
        self.ticket = ticket.clone();
        self.fetching = true;
        self.focus = Some(self.name.read(cx).focus.clone());
        self.call(
            move |rpc| async move {
                AssemblyServiceClient::new(rpc.channel)
                    .fetch(
                        rpc.identity
                            .request(v1::AssemblyServiceFetchRequest { url: ticket }),
                    )
                    .await?
                    .into_inner()
                    .ticket
                    .ok_or_else(|| Status::data_loss("Ticket unavailable"))
            },
            |this, result, cx| {
                this.fetching = false;
                match result {
                    Ok(data) => {
                        for (field, value) in [
                            (&this.name, data.title),
                            (&this.description, data.body),
                            (&this.branch, data.branch_description),
                        ] {
                            if field.read(cx).text().trim().is_empty() {
                                field.update(cx, |field, cx| field.set(value, cx));
                            }
                        }
                    }
                    Err(error) => this.ticket_error = error.message().into(),
                }
                this.preview(cx);
            },
            cx,
        );
    }

    pub(super) fn resolve(&mut self, cx: &mut Context<Self>) {
        let text = self.name.read(cx).text();
        match self.source.resolve(text, self.issue_repo()) {
            Ok(ticket) => {
                self.name
                    .update(cx, |field, cx| field.set(String::new(), cx));
                self.fetch(ticket, cx);
            }
            Err(message) => {
                self.error = message.into();
                if self.source != Source::Linear
                    && self.issue_repo().is_none()
                    && positive_number(text.trim().trim_start_matches('#'))
                {
                    self.choose_source(Source::GitHub, cx);
                    let number = self.name.read(cx).focus.clone();
                    self.choose_issue_repo(number, cx);
                }
            }
        }
    }
}

#[test]
fn issue_numbers_need_unambiguous_repositories_and_links_pass_through_to_go() {
    assert_eq!(
        Source::Linear.resolve("pay-212", None),
        Ok("https://linear.app/issue/PAY-212".into())
    );
    assert_eq!(
        Source::GitHub.resolve("123", Some("org/app")),
        Ok("https://github.com/org/app/issues/123".into())
    );
    assert!(Source::Name.resolve("#123", None).is_err());
    assert!(Source::GitHub.resolve("0", Some("org/app")).is_err());
    let url = "https://linear.app/team/issue/PAY-212";
    assert_eq!(Source::Name.resolve(url, None), Ok(url.into()));
}

#[test]
fn github_issue_number_never_defaults_to_the_first_of_two_repositories() {
    let picks = ["org/a", "org/b"].map(|id| v1::RepoPick {
        id: id.into(),
        ..Default::default()
    });
    let resolve = |selected: &[v1::RepoPick], explicit: Option<&str>| {
        Source::Name.resolve("#123", repository(explicit, selected))
    };
    assert!(resolve(&picks, None).is_err());
    assert_eq!(
        resolve(&picks[..1], None),
        Ok("https://github.com/org/a/issues/123".into())
    );
    assert_eq!(
        resolve(&picks, Some("org/b")),
        Ok("https://github.com/org/b/issues/123".into())
    );
}
