use crate::strings;
use serde_json::{Value, json};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    task::JoinHandle,
    time::timeout,
};

const FORMAT: u64 = 1;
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

/// Why there is no connection, which chooses the headline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reason {
    Lost,
    Unreachable,
    Refused,
    HostKey,
    NoDaemon,
    NotFound,
    Version,
    /// The host is there, but its window did not open.
    Window,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Down {
    /// Whether the link is trying again by itself.
    pub again: bool,
    pub reason: Reason,
    /// All that ssh said, or qrouton's words if own is set.
    pub text: String,
    pub own: bool,
    /// The host's build, if its daemon gave one.
    pub build: String,
}

impl Down {
    fn ours(text: &str) -> Self {
        Self {
            text: text.into(),
            own: true,
            ..Default::default()
        }
    }

    pub(crate) fn said(reason: Reason, text: String) -> Self {
        Self {
            reason,
            text,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    /// The socket that reaches the host's daemon.
    Up(PathBuf),
    Down(Down),
}

/// What ssh is waiting to be told, in its own words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: u64,
    pub text: String,
}

impl Question {
    /// Whether ssh asks if an unknown host may be trusted. It asks nothing about
    /// a key that has changed.
    pub(crate) fn trust(&self) -> bool {
        self.text.contains("(yes/no")
    }
}

/// An answer to ssh. It has no Debug, so that no log or error can print it.
pub struct Secret(String);

impl Secret {
    pub fn new(text: String) -> Self {
        Self(text)
    }
}

pub enum Order {
    /// Attempt again. Only an attempt that may ask can put a question here.
    Try {
        ask: bool,
    },
    Answer(u64, Secret),
    /// Ends the attempt that this holder asked for.
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub status: Status,
    pub question: Option<Question>,
}

/// A hold on the link to a host. Only the link retries, so this never signs in by
/// itself. Dropping it closes the child's stdin, which lets go.
pub(crate) struct Link {
    host: String,
    pub(crate) launcher: PathBuf,
    /// The private directory that every socket must be in.
    pub(crate) dir: PathBuf,
    news: News,
    /// What the link last said was wrong, for when a new attempt is cancelled.
    before: Option<Down>,
    child: Option<Connect>,
    /// A child is wanted, and has not been started.
    wanted: bool,
    /// Messages that the child has not been given yet.
    unsent: Vec<u8>,
    /// Until this holder's own attempt ends, the news is somebody else's.
    trying: bool,
}

struct Connect {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    said: JoinHandle<String>,
}

impl Link {
    pub fn new(host: String, launcher: PathBuf, dir: PathBuf, ask: bool) -> Self {
        let mut link = Self {
            host,
            launcher,
            dir,
            news: News {
                status: Status::Connecting,
                question: None,
            },
            before: None,
            child: None,
            wanted: false,
            unsent: Vec::new(),
            trying: false,
        };
        link.order(Order::Try { ask });
        link
    }

    pub fn news(&self) -> &News {
        &self.news
    }

    pub fn order(&mut self, order: Order) {
        let message = match order {
            Order::Try { ask } => {
                if let Status::Down(down) = &self.news.status {
                    self.before = Some(down.clone());
                }
                self.news.status = Status::Connecting;
                self.wanted = self.child.is_none();
                self.trying = true;
                json!({"verb": "try", "ask": ask})
            }
            _ if self.child.is_none() => return,
            // It is for a question that has gone, perhaps with another in its place.
            Order::Answer(id, _) if self.news.question.as_ref().map(|q| q.id) != Some(id) => return,
            Order::Answer(id, text) => json!({"verb": "answer", "id": id, "text": text.0}),
            Order::Cancel => json!({"verb": "cancel"}),
        };
        self.news.question = None;
        self.unsent.extend(message.to_string().into_bytes());
        self.unsent.push(b'\n');
    }

    /// Returns when there is news. Dropping the future loses nothing.
    pub async fn changed(&mut self) {
        loop {
            let previous = self.news.clone();
            if let Err(down) = self.next().await {
                self.child = None;
                self.unsent.clear();
                self.trying = false;
                self.news = News {
                    status: Status::Down(down),
                    question: None,
                };
            }
            if self.news != previous {
                return;
            }
        }
    }

    /// Moves one message in either direction, or gives what ended the child.
    async fn next(&mut self) -> Result<(), Down> {
        if std::mem::take(&mut self.wanted) {
            self.child = Some(self.start()?);
        }
        let Some(child) = &mut self.child else {
            std::future::pending::<()>().await;
            return Ok(());
        };
        let line = tokio::select! {
            sent = child.stdin.write(&self.unsent), if !self.unsent.is_empty() => {
                // A failure means that the child has gone, which its stdout shows.
                let sent = sent.unwrap_or(self.unsent.len());
                self.unsent.drain(..sent);
                return Ok(());
            }
            line = child.lines.next_line() => line,
        };
        if let Ok(Some(line)) = line {
            return self.read(&line).map_err(Down::ours);
        }
        let said = timeout(Duration::from_secs(1), &mut child.said).await;
        let said = said.ok().and_then(Result::ok).unwrap_or_default();
        Err(if said.trim().is_empty() {
            Down::ours(strings::LINK_ENDED)
        } else {
            Down::said(Reason::Other, said)
        })
    }

    fn start(&self) -> Result<Connect, Down> {
        if !trusted(&self.launcher) {
            return Err(Down::ours(strings::BAD_LAUNCHER));
        }
        let mut child = Command::new(&self.launcher)
            .args(["connect", "--json", "--", &self.host])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| Down::said(Reason::Other, error.to_string()))?;
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let said = tokio::spawn(words(child.stderr.take().unwrap()));
        Ok(Connect {
            _child: child,
            stdin,
            lines,
            said,
        })
    }

    fn read(&mut self, line: &str) -> Result<(), &'static str> {
        let message: Value = serde_json::from_str(line).map_err(|_| strings::REOPEN)?;
        if message["format"].as_u64() != Some(FORMAT) {
            return Err(strings::REOPEN);
        }
        let text = |key: &str| message[key].as_str().unwrap_or_default().to_owned();
        let id = message["id"].as_u64();
        match message["kind"].as_str() {
            Some("question") => {
                let id = id.ok_or(strings::REOPEN)?;
                let text = text("question");
                self.news.question = Some(Question { id, text });
                return Ok(());
            }
            Some("withdrawn") => {
                self.news.question.take_if(|asked| Some(asked.id) == id);
                return Ok(());
            }
            Some("state") => (),
            _ => return Ok(()),
        }
        let tried = message["tried"] == true;
        if self.trying && !tried {
            return Ok(());
        }
        self.trying = false;
        let again = match message["state"].as_str() {
            Some("connecting") => {
                self.news.status = Status::Connecting;
                return Ok(());
            }
            Some("up") => {
                let socket = PathBuf::from(text("socket"));
                let ours = socket.parent() == Some(&self.dir)
                    && socket.extension().is_some_and(|ext| ext == "grpc");
                if !ours {
                    return Err(strings::BAD_LAUNCHER);
                }
                self.before = None;
                self.news = News {
                    status: Status::Up(socket),
                    question: None,
                };
                return Ok(());
            }
            Some("retrying") => true,
            Some("stopped") => false,
            _ => return Err(strings::REOPEN),
        };
        let mut down = Down {
            again,
            reason: match message["reason"].as_str() {
                Some("lost") => Reason::Lost,
                Some("unreachable") => Reason::Unreachable,
                Some("refused") => Reason::Refused,
                Some("host_key") => Reason::HostKey,
                Some("no_daemon") => Reason::NoDaemon,
                Some("not_found") => Reason::NotFound,
                Some("version") => Reason::Version,
                _ => Reason::Other,
            },
            text: text("text"),
            own: message["own"] == true,
            build: text("build"),
        };
        // An attempt that was cancelled has nothing to say of why the link is down.
        if tried && down == Down::default() {
            down = self.before.take().unwrap_or_default();
            down.again = false;
        }
        self.news = News {
            status: Status::Down(down),
            question: None,
        };
        Ok(())
    }
}

/// All that a child says before it ends, within reason.
pub(crate) async fn words(mut from: impl AsyncRead + Unpin) -> String {
    let mut said = Vec::new();
    let _ = (&mut from).take(WORDS).read_to_end(&mut said).await;
    let _ = tokio::io::copy(&mut from, &mut tokio::io::sink()).await;
    String::from_utf8_lossy(&said).into_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // Some shells' echo would turn the \n in a message into a new line.
    const SAY: &str = r#"say() { printf '%s\n' "$1"; }"#;

    /// A qrouton whose connect --json is this shell script.
    pub(crate) fn scripted(dir: &Path, script: &str) -> PathBuf {
        let (bin, text) = (dir.join("qrouton"), dir.join("qrouton.script"));
        std::fs::write(&text, format!("#!/bin/sh\n{SAY}\n{script}\n")).unwrap();
        // Another test's child could inherit a descriptor open for writing here, and
        // the exec would fail. A copy made by a process of its own cannot leak one.
        let copied = std::process::Command::new("install")
            .args(["-m", "700"])
            .args([&text, &bin])
            .status();
        assert!(copied.unwrap().success());
        bin
    }

    pub(crate) fn link(dir: &Path, script: &str) -> Link {
        Link::new("forge".into(), scripted(dir, script), dir.into(), false)
    }

    async fn next(link: &mut Link) -> Status {
        timeout(Duration::from_secs(10), link.changed())
            .await
            .expect("no news from the link");
        assert_eq!(link.news().question, None);
        link.news().status.clone()
    }

    fn down(again: bool, reason: Reason, text: &str) -> Status {
        Status::Down(Down {
            again,
            ..Down::said(reason, text.into())
        })
    }

    // Catches a window that attaches on somebody else's news, alters ssh's words, or
    // asks before anybody can answer.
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
            down(false, Reason::Refused, "  a: Permission denied.\n\nbye")
        );
        link.order(Order::Try { ask: true });
        assert_eq!(link.news().status, Status::Connecting);
        assert_eq!(next(&mut link).await, Status::Up(socket.clone()));
        assert_eq!(next(&mut link).await, down(true, Reason::Lost, "gone"));
        assert_eq!(next(&mut link).await, Status::Up(socket));
        let asked = std::fs::read_to_string(dir.path().join("qrouton.asked")).unwrap();
        let sent: Vec<Value> = asked
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            sent,
            [
                json!({"verb": "try", "ask": false}),
                json!({"verb": "try", "ask": true})
            ]
        );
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
            assert_eq!(
                next(&mut link).await,
                Status::Down(Down::ours(want)),
                "{line}"
            );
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
        assert_eq!(
            next(&mut link).await,
            down(false, Reason::Other, "qrouton: no link\n")
        );
        assert!(
            timeout(Duration::from_millis(300), link.changed())
                .await
                .is_err()
        );
        assert_eq!(runs(), "run\n");
        link.order(Order::Try { ask: true });
        next(&mut link).await;
        assert_eq!(runs(), "run\nrun\n");
    }

    // Catches a question that stays after ssh has stopped waiting, an answer sent to
    // the wrong one, and a cancelled attempt that loses why the link is down.
    #[tokio::test]
    async fn a_question_goes_when_it_is_answered_withdrawn_or_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let mut link = link(
            dir.path(),
            r#"take() { read -r line; echo "$line" >> "$0.sent"; }
ask() { say "{\"format\":1,\"kind\":\"question\",\"id\":$1,\"question\":\"me@forge's password: \"}"; }
take
say '{"format":1,"kind":"state","state":"stopped","reason":"refused","text":"no","tried":true}'
take; ask 7; take; ask 8; say '{"format":1,"kind":"withdrawn","id":8}'
ask 9; take
say '{"format":1,"kind":"state","state":"stopped","tried":true}'
read -r end"#,
        );
        let refused = down(false, Reason::Refused, "no");
        assert_eq!(next(&mut link).await, refused);
        link.order(Order::Try { ask: true });
        let mut asked = Vec::new();
        while asked.last() != Some(&Some(9)) {
            timeout(Duration::from_secs(10), link.changed())
                .await
                .unwrap();
            assert_eq!(link.news().status, Status::Connecting);
            let id = link.news().question.as_ref().map(|q| q.id);
            asked.push(id);
            if id == Some(7) {
                assert_eq!(
                    link.news().question.as_ref().unwrap().text,
                    "me@forge's password: "
                );
                link.order(Order::Answer(7, Secret::new("a \"b\"\\".into())));
                assert_eq!(link.news().question, None);
            }
        }
        assert_eq!(asked, [Some(7), Some(8), None, Some(9)]);
        link.order(Order::Cancel);
        assert_eq!(next(&mut link).await, refused);
        let sent = std::fs::read_to_string(dir.path().join("qrouton.sent")).unwrap();
        let sent: Vec<Value> = sent
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            sent[2],
            json!({"verb": "answer", "id": 7, "text": "a \"b\"\\"})
        );
        assert_eq!(sent[3], json!({"verb": "cancel"}));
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
