use crate::{link::trusted, strings};
use serde_json::Value;
use std::{
    path::Path,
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
pub(super) struct Restarting(JoinHandle<Result<Option<String>, Halt>>);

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
        let names = restart.names.clone();
        Ok(Self(tokio::spawn(async move {
            match child.wait_with_output().await {
                Ok(output) => result(&output, &names),
                Err(error) => Err(Halt::Unknown(error.to_string())),
            }
        })))
    }

    /// What the new window should say, once the new daemon has tried every session.
    pub async fn ended(&mut self) -> Result<Option<String>, Halt> {
        (&mut self.0)
            .await
            .unwrap_or_else(|error| Err(Halt::Unknown(error.to_string())))
    }
}

fn result(output: &Output, names: &[(String, String)]) -> Result<Option<String>, Halt> {
    let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    let reason = || report["reason"].as_str().unwrap_or_default().to_owned();
    match report["result"].as_str() {
        // For nothing, another window restarted it first, or no daemon was left to.
        Some("nothing" | "restarted") => Ok(unopened(&report, names)),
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

fn unopened(report: &Value, names: &[(String, String)]) -> Option<String> {
    if report["unconfirmed"] == true {
        return Some(strings::restart::UNCONFIRMED.into());
    }
    let lines: Vec<_> = report["unopened"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|said| {
            let (slug, reason) = said.split_once(": ").unwrap_or((said, ""));
            let named = names.iter().find(|(known, _)| known == slug);
            strings::restart::not_reopened(named.map_or(slug, |(_, name)| name), reason)
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn read(stdout: &str, stderr: &str) -> Result<Option<String>, Halt> {
        let output = Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        result(&output, &[("squid".into(), "Feed the squid".into())])
    }

    // Catches a restart whose outcome nobody knows said to have stopped nothing, and a
    // session that did not come back left out of the notice.
    #[test]
    fn each_result_of_the_command_says_only_what_is_known() {
        let why = || "too old".to_owned();
        for (stdout, want) in [
            (r#"{"result":"restarted","build":"1.8.0"}"#, Ok(None)),
            (r#"{"result":"nothing","reason":"already"}"#, Ok(None)),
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
            Ok(Some(
                "“Feed the squid” did not reopen: no such file: a\n“crab” did not reopen: gone"
                    .into()
            ))
        );
        assert_eq!(
            read(r#"{"result":"restarted","unconfirmed":true}"#, ""),
            Ok(Some(strings::restart::UNCONFIRMED.into()))
        );
    }
}
