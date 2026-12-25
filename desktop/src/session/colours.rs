use super::{View, editing_repos};
use crate::theme::REPO_INKS;
use std::{
    collections::{HashMap, HashSet},
    fs::{DirBuilder, File},
    io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::task::JoinSet;

type Palette = HashMap<String, u32>;

#[derive(Default)]
pub(super) struct Colours {
    root: Option<PathBuf>,
    seen: HashSet<String>,
    queued: Vec<String>,
    pending: JoinSet<(Option<PathBuf>, Arc<Palette>)>,
}

impl Colours {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            ..Default::default()
        }
    }

    pub fn sync(&mut self, view: &View) {
        for name in view
            .chrome
            .sessions
            .iter()
            .filter_map(|row| editing_repos(row).next())
        {
            if !view.repo_colours.contains_key(name) && self.seen.insert(name.to_owned()) {
                self.queued.push(name.to_owned());
            }
        }
        if !self.pending.is_empty() || self.queued.is_empty() {
            return;
        }
        let missing = std::mem::take(&mut self.queued);
        let root = self.root.take();
        let mut current = view.repo_colours.clone();
        self.pending.spawn_blocking(move || {
            if let Some(root) = root
                && let Ok(saved) = reconcile(&root, &missing)
            {
                return (Some(root), Arc::new(saved));
            }
            assign(Arc::make_mut(&mut current), missing);
            (None, current)
        });
    }

    pub async fn receive(&mut self) -> Arc<Palette> {
        if self.pending.is_empty() {
            return std::future::pending().await;
        }
        let (root, palette) = self.pending.join_next().await.unwrap().unwrap();
        self.root = root;
        palette
    }
}

fn assign(palette: &mut Palette, names: impl IntoIterator<Item = String>) {
    for name in names {
        let next = REPO_INKS[palette.len() % REPO_INKS.len()];
        palette.entry(name).or_insert(next);
    }
}

fn reconcile(root: &Path, missing: &[String]) -> io::Result<Palette> {
    DirBuilder::new().recursive(true).mode(0o700).create(root)?;
    let lock = File::options()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join("repositories.lock"))?;
    lock.lock()?;
    let path = root.join("repositories.json");
    let mut names: Vec<String> = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
    {
        Ok(file) => serde_json::from_reader(file)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut palette = Palette::new();
    assign(&mut palette, names.iter().cloned());
    if names.len() != palette.len() || palette.contains_key("") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let old_len = names.len();
    for name in missing {
        if !palette.contains_key(name) {
            names.push(name.clone());
            assign(&mut palette, [name.clone()]);
        }
    }
    if names.len() != old_len {
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut temp, &names)?;
        temp.persist(path)?;
    }
    Ok(palette)
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrouton_rpc::v1::{SessionRepo, SessionRow};
    use std::{fs, os::unix::fs::PermissionsExt};

    fn session(name: &str) -> SessionRow {
        SessionRow {
            repos: vec![
                SessionRepo {
                    name: "docs/readme".into(),
                    role: "reference".into(),
                },
                SessionRepo {
                    name: name.into(),
                    role: "editing".into(),
                },
            ],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn first_editing_repo_keeps_its_ink_through_reorder_restart_and_palette_wrap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("state");
        let mut colours = Colours::new(Some(root.clone()));
        let mut view = View::default();
        view.chrome.sessions = ["one/api", "two/api", "one/api", "c", "d", "e", "f"]
            .map(session)
            .into();
        colours.sync(&view);
        view.chrome.sessions = ["g", "two/api"].map(session).into();
        colours.sync(&view);
        view.chrome.sessions = ["h", "g"].map(session).into();
        view.repo_colours = colours.receive().await;
        colours.sync(&view);
        view.repo_colours = colours.receive().await;
        assert_eq!(view.repo_colours.len(), 8);
        assert_eq!(view.repo_colours["g"], REPO_INKS[1]);
        assert_eq!(view.repo_colours["h"], REPO_INKS[2]);
        assert_eq!(view.repo_colours["one/api"], REPO_INKS[0]);
        assert_eq!(view.repo_colours["two/api"], REPO_INKS[1]);
        assert_eq!(view.repo_colours["f"], REPO_INKS[0]);
        assert_eq!(
            fs::metadata(root.join("repositories.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        let reopened = reconcile(&root, &["two/api".into(), "new".into()]).unwrap();
        assert_eq!(reopened["new"], REPO_INKS[3]);
        for (repo, ink) in view.repo_colours.iter() {
            assert_eq!(reopened[repo], *ink);
        }
    }

    #[test]
    fn concurrent_windows_merge_their_repositories_under_the_same_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let count = 8;
        let barrier = std::sync::Barrier::new(count);
        let saved = std::thread::scope(|scope| {
            let writers = (0..count)
                .map(|i| {
                    let barrier = &barrier;
                    scope.spawn(move || {
                        let repo = format!("org/{i}");
                        barrier.wait();
                        let state = reconcile(root, &["shared".into(), repo.clone()]).unwrap();
                        (repo.clone(), state[&repo])
                    })
                })
                .collect::<Vec<_>>();
            writers
                .into_iter()
                .map(|w| w.join().unwrap())
                .collect::<Vec<_>>()
        });
        let merged = reconcile(root, &[]).unwrap();
        assert_eq!(merged.len(), count + 1);
        for (key, ink) in saved {
            assert_eq!(merged[&key], ink);
        }
    }

    #[tokio::test]
    async fn invalid_or_unwritable_state_preserves_the_file_and_in_memory_colours() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            dir.path().join("repositories.json"),
            dir.path().join("blocked"),
        ] {
            fs::write(&path, "broken").unwrap();
            let root = if path.ends_with("blocked") {
                path.clone()
            } else {
                dir.path().to_owned()
            };
            let mut colours = Colours::new(Some(root));
            let mut view = View::default();
            view.chrome.sessions = ["one", "two"].map(session).into();
            colours.sync(&view);
            view.repo_colours = colours.receive().await;
            view.chrome.sessions = ["three", "one"].map(session).into();
            colours.sync(&view);
            let palette = colours.receive().await;
            assert_eq!(palette["one"], REPO_INKS[0]);
            assert_eq!(palette["three"], REPO_INKS[2]);
            assert_eq!(fs::read_to_string(path).unwrap(), "broken");
        }
    }
}
