use crate::strings;
use serde_json::Value;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    task::JoinHandle,
    time::timeout,
};

const FORMAT: u64 = 1;
/// It may not ask, because nothing in this window can answer yet.
const TRY: &[u8] = b"{\"verb\":\"try\"}\n";
/// Bounds what is kept of a child that fails noisily.
const WORDS: u64 = 64 << 10;

/// Whether this user or root owns bin, and nobody else can change it.
pub(crate) fn trusted(bin: &Path) -> bool {
    bin.symlink_metadata().is_ok_and(|info| {
        info.is_file()
            && info.mode() & 0o022 == 0
            && (info.uid() == 0 || info.uid() == unsafe { libc::getuid() })
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Connecting,
    /// The socket that reaches the host's daemon.
    Up(PathBuf),
    /// Whether the link is trying again, and why it has to.
    Down {
        again: bool,
        text: String,
    },
}

/// A window's hold on the link to its host. Only the link retries, so this never
/// signs in by itself. Dropping it closes the child's stdin, which lets go.
pub(crate) struct Link {
    host: String,
    launcher: PathBuf,
    /// The private directory that every socket must be in.
    dir: PathBuf,
    status: Status,
    child: Option<Connect>,
    /// An attempt is wanted, and has not been sent.
    unsent: bool,
    /// Until this window's own attempt ends, the news is somebody else's.
    trying: bool,
}

struct Connect {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    said: JoinHandle<String>,
}

impl Link {
    pub fn new(host: String, launcher: PathBuf, dir: PathBuf) -> Self {
        Self {
            host,
            launcher,
            dir,
            status: Status::Connecting,
            child: None,
            unsent: true,
            trying: true,
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Has the link attempt again, which asks nobody.
    pub fn retry(&mut self) {
        self.status = Status::Connecting;
        self.unsent = true;
        self.trying = true;
    }

    /// Returns when the status changes. Dropping the future loses nothing.
    pub async fn changed(&mut self) {
        loop {
            let next = self.next().await;
            if next != self.status {
                self.status = next;
                return;
            }
        }
    }

    async fn next(&mut self) -> Status {
        loop {
            if self.unsent && self.child.is_none() {
                match self.start() {
                    Ok(child) => self.child = Some(child),
                    Err(text) => return self.end(text),
                }
            }
            let Some(child) = &mut self.child else {
                std::future::pending::<()>().await;
                continue;
            };
            if self.unsent {
                // A failure means that the child has gone, which its stdout shows.
                let _ = child.stdin.write_all(TRY).await;
                self.unsent = false;
            }
            let Ok(Some(line)) = child.lines.next_line().await else {
                let said = timeout(Duration::from_secs(1), &mut child.said).await;
                let said = said.ok().and_then(Result::ok).unwrap_or_default();
                return self.end(if said.trim().is_empty() {
                    strings::LINK_ENDED.into()
                } else {
                    said
                });
            };
            match self.read(&line) {
                Ok(Some(status)) => return status,
                Ok(None) => (),
                Err(text) => return self.end(text.into()),
            }
        }
    }

    fn end(&mut self, text: String) -> Status {
        self.child = None;
        self.unsent = false;
        self.trying = false;
        Status::Down { again: false, text }
    }

    fn start(&self) -> Result<Connect, String> {
        if !trusted(&self.launcher) {
            return Err(strings::BAD_LAUNCHER.into());
        }
        let mut child = Command::new(&self.launcher)
            .args(["connect", "--json", "--", &self.host])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut stderr = child.stderr.take().unwrap();
        let said = tokio::spawn(async move {
            let mut said = Vec::new();
            let _ = (&mut stderr).take(WORDS).read_to_end(&mut said).await;
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
            String::from_utf8_lossy(&said).into_owned()
        });
        Ok(Connect {
            _child: child,
            stdin,
            lines,
            said,
        })
    }

    /// Reads one message, which is news only if it is a state that counts.
    fn read(&mut self, line: &str) -> Result<Option<Status>, &'static str> {
        let message: Value = serde_json::from_str(line).map_err(|_| strings::REOPEN)?;
        if message["format"].as_u64() != Some(FORMAT) {
            return Err(strings::REOPEN);
        }
        if message["kind"] != "state" || self.trying && message["tried"] != true {
            return Ok(None);
        }
        self.trying = false;
        let again = match message["state"].as_str() {
            Some("connecting") => return Ok(Some(Status::Connecting)),
            Some("up") => {
                let socket = PathBuf::from(message["socket"].as_str().unwrap_or_default());
                let ours = socket.parent() == Some(&self.dir)
                    && socket.extension().is_some_and(|ext| ext == "grpc");
                return if ours {
                    Ok(Some(Status::Up(socket)))
                } else {
                    Err(strings::BAD_LAUNCHER)
                };
            }
            Some("retrying") => true,
            Some("stopped") => false,
            _ => return Err(strings::REOPEN),
        };
        let text = message["text"].as_str().unwrap_or_default().to_owned();
        Ok(Some(Status::Down { again, text }))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // Some shells' echo would turn the \n in a message into a new line.
    const SAY: &str = r#"say() { printf '%s\n' "$1"; }"#;

    /// A qrouton whose connect --json is this shell script.
    pub(crate) fn scripted(dir: &Path, script: &str) -> PathBuf {
        let bin = dir.join("qrouton");
        let mut file = tempfile::NamedTempFile::new_in(dir).unwrap();
        std::io::Write::write_all(
            &mut file,
            format!("#!/bin/sh\n{SAY}\n{script}\n").as_bytes(),
        )
        .unwrap();
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .unwrap();
        // A descriptor still open for writing would make the exec fail.
        file.into_temp_path().persist(&bin).unwrap();
        bin
    }

    pub(crate) fn link(dir: &Path, script: &str) -> Link {
        Link::new("forge".into(), scripted(dir, script), dir.into())
    }

    async fn next(link: &mut Link) -> Status {
        timeout(Duration::from_secs(10), link.changed())
            .await
            .expect("no news from the link");
        link.status().clone()
    }

    fn down(again: bool, text: &str) -> Status {
        Status::Down {
            again,
            text: text.into(),
        }
    }

    // Catches a window that attaches on somebody else's news, alters ssh's words, or
    // makes an attempt that could ask.
    #[tokio::test]
    async fn a_window_follows_its_own_attempt_and_then_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("link-1-ab.grpc");
        let mut link = link(
            dir.path(),
            &format!(
                r#"[ "$*" = "connect --json -- forge" ] || exit 9
say '{{"format":1,"kind":"state","state":"up","socket":"{0}"}}'
read -r try; echo "$try" >> "$0.asked"
say '{{"format":1,"kind":"output","output":"aGk="}}'
say '{{"format":1,"kind":"state","state":"connecting"}}'
say '{{"format":1,"kind":"state","state":"stopped","reason":"refused","text":"  a: Permission denied.\n\nbye","tried":true}}'
read -r try; echo "$try" >> "$0.asked"
say '{{"format":1,"kind":"state","state":"up","socket":"{0}","tried":true}}'
say '{{"format":1,"kind":"state","state":"retrying","reason":"lost","text":"gone"}}'
say '{{"format":1,"kind":"state","state":"up","socket":"{0}"}}'
read -r end"#,
                socket.display()
            ),
        );
        assert_eq!(
            next(&mut link).await,
            down(false, "  a: Permission denied.\n\nbye")
        );
        link.retry();
        assert_eq!(link.status(), &Status::Connecting);
        assert_eq!(next(&mut link).await, Status::Up(socket.clone()));
        assert_eq!(next(&mut link).await, down(true, "gone"));
        assert_eq!(next(&mut link).await, Status::Up(socket));
        let asked = std::fs::read_to_string(dir.path().join("qrouton.asked")).unwrap();
        assert_eq!(asked, "{\"verb\":\"try\"}\n".repeat(2));
    }

    // Catches a guess at messages this build does not know, and a socket outside the
    // private directory.
    #[tokio::test]
    async fn messages_from_another_build_ask_for_the_window_to_be_reopened() {
        for (line, want) in [
            (
                r#"{"format":2,"kind":"state","state":"up","tried":true}"#,
                strings::REOPEN,
            ),
            ("not a message", strings::REOPEN),
            (
                r#"{"format":1,"kind":"state","state":"resting","tried":true}"#,
                strings::REOPEN,
            ),
            (
                r#"{"format":1,"kind":"state","state":"up","socket":"/tmp/other.grpc","tried":true}"#,
                strings::BAD_LAUNCHER,
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut link = link(
                dir.path(),
                &format!("say '{line}'\nread -r end; read -r end"),
            );
            assert_eq!(next(&mut link).await, down(false, want), "{line}");
        }
    }

    // Catches a dead child restarted in a loop, which would be a second retry policy,
    // and its own words lost.
    #[tokio::test]
    async fn a_child_that_ends_says_why_and_returns_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let mut link = link(
            dir.path(),
            "echo run >> \"$0.runs\"; echo 'qrouton: no link' >&2; exit 1",
        );
        let runs = || std::fs::read_to_string(dir.path().join("qrouton.runs")).unwrap();
        assert_eq!(next(&mut link).await, down(false, "qrouton: no link\n"));
        assert!(
            timeout(Duration::from_millis(300), link.changed())
                .await
                .is_err()
        );
        assert_eq!(runs(), "run\n");
        link.retry();
        next(&mut link).await;
        assert_eq!(runs(), "run\nrun\n");
    }

    // Catches a hold that outlives its window, and with it the sign-in.
    #[tokio::test]
    async fn dropping_the_link_ends_its_child() {
        let dir = tempfile::tempdir().unwrap();
        let mut link = link(
            dir.path(),
            r#"read -r try
say '{"format":1,"kind":"state","state":"stopped","text":"x","tried":true}'
read -r end; echo ended > "$0.ended""#,
        );
        next(&mut link).await;
        drop(link);
        for _ in 0..500 {
            if dir.path().join("qrouton.ended").exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the child is still waiting");
    }

    #[test]
    fn a_launcher_that_others_can_change_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let bin = scripted(dir.path(), "");
        assert!(trusted(&bin));
        std::os::unix::fs::symlink(&bin, dir.path().join("linked")).unwrap();
        assert!(!trusted(&dir.path().join("linked")));
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o720)).unwrap();
        assert!(!trusted(&bin));
    }
}
