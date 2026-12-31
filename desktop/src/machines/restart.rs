use crate::{link::trusted, strings};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Output, Stdio},
};
use tokio::{process::Command, task::JoinHandle};

/// What the window that replaces this one needs after a restart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Restart {
    /// The session on screen. Empty is the dashboard.
    pub session: String,
    /// Every session's name by its slug, for any that does not reopen.
    pub names: Vec<(String, String)>,
}

/// What a restart that went through leaves for the new window.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Restarted {
    /// The qrouton that took over, which may be in another folder than this window's.
    pub program: Option<PathBuf>,
    /// The session to show, unless it may not have reopened. Empty is the dashboard.
    pub session: String,
    /// What the new window should say.
    pub notice: Option<String>,
}

/// Why a restart did not end in a new window.
#[derive(Clone, Debug, PartialEq)]
pub enum Halt {
    /// The installed build is unfit, so nothing was stopped.
    Unusable(String),
    /// Nothing was stopped.
    Refused(String),
    /// The command ended without a result, so agents may have been stopped.
    Unknown(String),
    /// The restart is done, and only the new window is missing.
    NoWindow(String),
}

/// The command that restarts the daemon. It goes on without this window, because one
/// that died half way would leave nobody to say which sessions came back.
pub(super) struct Restarting(JoinHandle<Result<Restarted, Halt>>);

impl Restarting {
    pub fn start(launcher: &Path, restart: &Restart) -> Result<Self, Halt> {
        if !trusted(launcher) {
            return Err(Halt::Refused(strings::BAD_LAUNCHER.into()));
        }
        let child = Command::new(launcher)
            .args(["possess", "restart", "--force", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| Halt::Refused(error.to_string()))?;
        let restart = restart.clone();
        Ok(Self(tokio::spawn(async move {
            match child.wait_with_output().await {
                Ok(output) => result(&output, &restart),
                Err(error) => Err(Halt::Unknown(error.to_string())),
            }
        })))
    }

    /// Ends once the new daemon has tried every session.
    pub async fn ended(&mut self) -> Result<Restarted, Halt> {
        (&mut self.0)
            .await
            .unwrap_or_else(|error| Err(Halt::Unknown(error.to_string())))
    }
}

fn result(output: &Output, restart: &Restart) -> Result<Restarted, Halt> {
    let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    let reason = || report["reason"].as_str().unwrap_or_default().to_owned();
    match report["result"].as_str() {
        // For nothing, another window restarted it first, or no daemon was left to.
        Some("nothing" | "restarted") => Ok(restarted(&report, restart)),
        Some("unusable") => Err(Halt::Unusable(reason())),
        Some("refused") => Err(Halt::Refused(reason())),
        _ => {
            let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            Err(Halt::Unknown(if said.is_empty() {
                strings::LAUNCH_ENDED.into()
            } else {
                said
            }))
        }
    }
}

fn restarted(report: &Value, restart: &Restart) -> Restarted {
    let program = report["program"].as_str().map(PathBuf::from);
    if report["unconfirmed"] == true {
        return Restarted {
            program,
            session: String::new(),
            notice: Some(strings::restart::UNCONFIRMED.into()),
        };
    }
    let mut session = restart.session.clone();
    let mut lines = Vec::new();
    let unopened = report["unopened"].as_array().into_iter().flatten();
    for said in unopened.filter_map(Value::as_str) {
        let (slug, reason) = said.split_once(": ").unwrap_or((said, ""));
        if slug == session {
            session.clear();
        }
        let named = restart.names.iter().find(|(known, _)| known == slug);
        let name = named.map_or(slug, |(_, name)| name);
        lines.push(strings::restart::not_reopened(name, reason));
    }
    Restarted {
        program,
        session,
        notice: (!lines.is_empty()).then(|| lines.join("\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn read(stdout: &str, stderr: &str) -> Result<Restarted, Halt> {
        let output = Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        let restart = Restart {
            session: "squid".into(),
            names: vec![("squid".into(), "Feed the squid".into())],
        };
        result(&output, &restart)
    }

    // Catches a restart whose outcome nobody knows said to have stopped nothing, and a
    // session that did not come back left out of the notice or shown by the new window.
    #[test]
    fn each_result_of_the_command_says_only_what_is_known() {
        let after = |program: Option<&str>, session: &str, notice: Option<&str>| {
            Ok(Restarted {
                program: program.map(PathBuf::from),
                session: session.into(),
                notice: notice.map(str::to_owned),
            })
        };
        let why = || "too old".to_owned();
        for (stdout, want) in [
            (
                r#"{"result":"restarted","program":"/new/qrouton"}"#,
                after(Some("/new/qrouton"), "squid", None),
            ),
            (
                r#"{"result":"nothing","reason":"already"}"#,
                after(None, "squid", None),
            ),
            (
                r#"{"result":"restarted","unopened":["crab: gone"]}"#,
                after(None, "squid", Some("“crab” did not reopen: gone")),
            ),
            (
                r#"{"result":"unusable","reason":"too old"}"#,
                Err(Halt::Unusable(why())),
            ),
            (
                r#"{"result":"refused","reason":"too old"}"#,
                Err(Halt::Refused(why())),
            ),
            ("", Err(Halt::Unknown("the socket closed".into()))),
            (
                r#"{"result":"later"}"#,
                Err(Halt::Unknown("the socket closed".into())),
            ),
        ] {
            assert_eq!(read(stdout, "the socket closed\n"), want, "{stdout}");
        }
        assert_eq!(
            read("", ""),
            Err(Halt::Unknown(strings::LAUNCH_ENDED.into()))
        );
        assert_eq!(
            read(
                r#"{"result":"restarted","unopened":["squid: no such file: a","crab: gone"]}"#,
                ""
            ),
            after(
                None,
                "",
                Some(
                    "“Feed the squid” did not reopen: no such file: a\n“crab” did not reopen: gone"
                )
            )
        );
        assert_eq!(
            read(r#"{"result":"restarted","unconfirmed":true}"#, ""),
            after(None, "", Some(strings::restart::UNCONFIRMED))
        );
    }
}
