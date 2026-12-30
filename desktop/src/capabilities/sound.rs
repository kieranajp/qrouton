//! The two sounds, and the files their player reads.

use qrouton_rpc::v1;
use std::{
    fs::{self, DirBuilder, OpenOptions, Permissions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sound {
    Finished,
    NeedsYou,
}

/// What the named session's agent is doing, or none if it has stopped or gone.
pub(super) fn live<'a>(chrome: &'a v1::ChromeFields, root: &[u8]) -> Option<&'a v1::AgentSummary> {
    let slug = root.rsplit(|c| *c == b'/').next().unwrap_or_default();
    let session = chrome
        .sessions
        .iter()
        .find(|session| session.slug.as_bytes() == slug)?;
    session.summary.as_ref().filter(|s| s.running)
}

impl Sound {
    /// The sound for the named session's state, or none if it no longer wants the user.
    pub fn wanted(chrome: &v1::ChromeFields, root: &[u8]) -> Option<Self> {
        match live(chrome, root)?.state.as_str() {
            "your_turn" => Some(Self::Finished),
            "needs_you" => Some(Self::NeedsYou),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Finished => "finished.wav",
            Self::NeedsYou => "needs-you.wav",
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Finished => include_bytes!("../../assets/sounds/finished.wav"),
            Self::NeedsYou => include_bytes!("../../assets/sounds/needs-you.wav"),
        }
    }

    /// The command that plays this, checked against the built-in copy as it is made.
    #[cfg(not(test))]
    pub fn player(self) -> Command {
        let file = dirs::cache_dir()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
            .and_then(|cache| self.file(&cache.join("qrouton").join("sounds")));
        self.command(file.ok().as_deref())
    }

    fn command(self, file: Option<&Path>) -> Command {
        #[cfg(target_os = "linux")]
        let mut cmd = Command::new("canberra-gtk-play");
        #[cfg(target_os = "linux")]
        match file {
            Some(file) => cmd.arg("-f").arg(file),
            None => cmd.args(["-i", "message-new-instant"]),
        };
        #[cfg(target_os = "macos")]
        let mut cmd = Command::new("/usr/bin/afplay");
        #[cfg(target_os = "macos")]
        cmd.arg(file.unwrap_or(Path::new("/System/Library/Sounds/Glass.aiff")));
        cmd
    }

    /// The file in `dir`, written again unless it holds exactly the built-in bytes.
    fn file(self, dir: &Path) -> io::Result<PathBuf> {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        fs::set_permissions(dir, Permissions::from_mode(0o700))?;
        let path = dir.join(self.name());
        // Reading a pipe left in its place would never finish.
        let intact = fs::symlink_metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.len() == self.bytes().len() as u64)
            && fs::read(&path).is_ok_and(|found| found == self.bytes());
        if !intact {
            static WRITES: AtomicU64 = AtomicU64::new(0);
            let write = WRITES.fetch_add(1, Ordering::Relaxed);
            let fresh = dir.join(format!("{}.{}.{write}", self.name(), std::process::id()));
            let _ = fs::remove_file(&fresh);
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&fresh)
                .and_then(|mut file| file.write_all(self.bytes()))
                .and_then(|()| fs::rename(&fresh, &path))
                .inspect_err(|_| {
                    let _ = fs::remove_file(&fresh);
                })?;
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn chrome(state: &str, running: bool) -> v1::ChromeFields {
        v1::ChromeFields {
            sessions: vec![v1::SessionRow {
                slug: "bill".into(),
                summary: Some(v1::AgentSummary {
                    state: state.into(),
                    running,
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    // Catches a chime for a session that no longer wants the user.
    #[test]
    fn only_a_live_question_or_finished_turn_in_the_named_session_can_chime() {
        for state in ["needs_you", "your_turn"] {
            let wanted = |running, root| Sound::wanted(&chrome(state, running), root);
            assert!(wanted(true, b"/tmp/bill").is_some(), "{state} is silent");
            assert_eq!(wanted(true, b"/tmp/other"), None);
            assert_eq!(wanted(false, b"/tmp/bill"), None);
        }
        for state in ["idle", "working"] {
            assert_eq!(Sound::wanted(&chrome(state, true), b"/tmp/bill"), None);
        }
    }

    // Catches the two sounds being swapped or merged.
    #[test]
    fn each_waiting_state_has_its_own_sound() {
        let dir = tempfile::tempdir().unwrap();
        for (state, name, seconds) in [
            ("your_turn", "finished.wav", 0.73),
            ("needs_you", "needs-you.wav", 0.86),
        ] {
            let sound = Sound::wanted(&chrome(state, true), b"/tmp/bill").unwrap();
            let file = sound.file(dir.path()).unwrap();
            assert_eq!(file, dir.path().join(name));
            // Two notes last 0.73 seconds and three last 0.86, at 96,000 bytes a second.
            let bytes = fs::read(&file).unwrap();
            assert_eq!(bytes.len(), 44 + (seconds * 96_000.) as usize);
            assert!(bytes.starts_with(b"RIFF"));
            let command = sound.command(Some(&file));
            assert_eq!(command.as_std().get_args().last(), Some(file.as_os_str()));
        }
    }

    // Catches playing a file that someone else wrote.
    #[test]
    fn a_changed_sound_file_is_replaced_before_it_plays() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sounds");
        let sound = Sound::NeedsYou;
        let other = home.path().join("other");
        let path = sound.file(&dir).unwrap();
        let mut same_length = sound.bytes().to_vec();
        same_length[100] ^= 1;
        fs::write(&other, sound.bytes()).unwrap();
        let changes: [&dyn Fn(); 4] = [
            &|| fs::write(&path, b"other").unwrap(),
            &|| fs::write(&path, &same_length).unwrap(),
            &|| fs::remove_file(&path).unwrap(),
            &|| {
                fs::remove_file(&path).unwrap();
                symlink(&other, &path).unwrap();
            },
        ];
        for change in changes {
            change();
            assert_eq!(sound.file(&dir).unwrap(), path);
            assert!(fs::symlink_metadata(&path).unwrap().is_file());
            assert_eq!(fs::read(&path).unwrap(), sound.bytes());
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::set_permissions(&dir, Permissions::from_mode(0o777)).unwrap();
        sound.file(&dir).unwrap();
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    // Catches silence, or a stranger's file, where the sound can't be written.
    #[test]
    fn a_sound_that_cannot_be_written_falls_back_to_the_system_one() {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("file"), "").unwrap();
        symlink(home.path(), home.path().join("link")).unwrap();
        fs::create_dir_all(home.path().join("taken/finished.wav/full")).unwrap();
        for dir in ["file", "link", "taken"] {
            assert!(
                Sound::Finished.file(&home.path().join(dir)).is_err(),
                "{dir}"
            );
        }
        let command = Sound::Finished.command(None);
        let last = command.as_std().get_args().last().unwrap();
        let system = match cfg!(target_os = "macos") {
            true => "/System/Library/Sounds/Glass.aiff",
            false => "message-new-instant",
        };
        assert_eq!(last, system);
    }
}
