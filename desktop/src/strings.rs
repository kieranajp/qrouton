use crate::machine::Machine;

pub const TIGHTENED_FONT: &str = "Qrouton Grotesk is Space Grotesk Bold 2.000, modified so that each letter sits 2.5 percent of the text size closer. It is under the Space Grotesk licence that follows.\n";
pub const USAGE: &str = "Use qrouton to open the workbench.";
pub const TITLE: &str = "Qrouton";
/// Matches the name of the Linux menu entry, so a dock groups the windows under it.
pub const APP_ID: &str = "qrouton";
pub const QUIT: &str = "Quit";
pub const SESSIONS: &str = "Sessions";
pub const DASHBOARD: &str = "Dashboard";
pub const PICK: &str = "Choose a saved session to resume its provider.";
pub const EMPTY: &str = "No sessions here.";
pub const CONNECTING: &str = "Connecting…";
pub const OPENING: &str = "Opening…";
pub const NOW: &str = "now";
pub const OFFLINE: &str = "Disconnected";
pub const RETRY: &str = "Retry";
pub const TIMEOUT: &str = "The workbench didn’t respond in time.";
pub const CLOSED: &str = "The workbench closed the connection.";
pub const WINDOW_ERROR: &str = "Couldn’t open the Qrouton window";
pub const RUNTIME_ERROR: &str = "Couldn’t start the session worker";

pub const WRITE_FAILED: &str = "Input failed. Check terminal control before typing again.";
pub const QUEUE_FULL: &str = "The terminal input queue is full. Input was not sent.";
pub const CANCELLED: &str = "The terminal changed. Some input may not have reached it.";
pub const CONVERSATION: &str = "Conversation";
pub const NEW_SHELL: &str = "New shell";
pub const MORE: &str = "More";
pub const KEEP_BESIDE: &str = "Keep beside another document";
pub const REMOVE_COMPARISON: &str = "Remove comparison";
pub const COPY_DOCUMENT: &str = "Copy document";
pub const COPY: &str = "Copy";
pub const PASTE: &str = "Paste";
pub fn exit(code: i32) -> String {
    format!("Exited · {code}")
}

pub const NO_DASHBOARD: &str = "The workbench did not provide a session list.";
pub const READY_ERROR: &str = "Couldn’t acknowledge this window to the launcher.";
// Each begins an answer that the launcher recognises.
pub const LAUNCH_FAILED: &str = "failed: ";
pub const CANNOT_DRAW: &str = "cannot draw: ";
pub const NO_DISPLAY: &str = "WAYLAND_DISPLAY and DISPLAY are both unset, so there is no display";
/// Names the machine that a repair is for, where it is not this one.
pub fn repair(hint: String, machine: &Machine) -> String {
    match machine.host() {
        Some(host) => format!("{hint} Do this on {host}."),
        None => hint,
    }
}
pub const UNSUPPORTED: &str = "This version of Qrouton can’t show this tab.";
pub const NO_DOCUMENT: &str = "The workbench did not send this document.";
pub const SETTINGS_CLOSED: &str = "Reconnect to the workbench to open Settings.";
pub fn document_error(error: &str) -> String {
    format!("Couldn’t open this document. {error}")
}
pub const BAD_LAUNCHER: &str = "Couldn’t verify the local Qrouton launcher or endpoint.";
pub const NO_DAEMON: &str = "No workbench found. Start qrouton and retry.";
pub const RESTARTING: &str = "The workbench stopped. Starting it again…";
pub const DAEMON_STOPPED: &str = "The workbench was stopped. Open qrouton again to start it.";
pub const REVIVE_TIMEOUT: &str = "It didn’t start in time.";
pub fn keeps_stopping(reason: &str) -> String {
    let reason = if reason.is_empty() {
        "Run qrouton possess to see why."
    } else {
        reason
    };
    format!("The workbench keeps stopping.\n\n{reason}")
}
pub const ELSEWHERE: &str = "These files are on another machine.";
pub const VIDEO_ELSEWHERE: &str =
    "This video is on another machine. Copy its path to open it there.";
pub const LINK_ENDED: &str = "The process that held the connection ended without saying why.";
pub const REOPEN: &str = "qrouton changed on this computer while the window was open. Close the window and open it again.";
/// Puts ssh's own words, unchanged, under what they mean for the window.
pub fn link_down(host: &str, again: bool, text: &str) -> String {
    let state = if again {
        format!("Lost the connection to {host}. Trying again.")
    } else {
        format!("Not connected to {host}.")
    };
    if text.is_empty() {
        state
    } else {
        format!("{state}\n\n{text}")
    }
}
pub const LAUNCH_ENDED: &str = "qrouton ended without saying why.";
pub fn connecting(host: Option<&str>) -> String {
    host.map_or_else(
        || CONNECTING.into(),
        |host| format!("Connecting to {host}…"),
    )
}
pub fn showing(host: &str) -> String {
    format!("This window shows {host}")
}
pub fn link_there(host: &str) -> String {
    format!("That link is on {host}")
}
pub const LINK_COPIED: &str =
    "Copied the command that brings it here. Run it, then copy the link into your browser.";
pub const REPLACED: &str =
    "The workbench restarted. Choose a session to reconnect. Pending input was discarded.";
pub const RESIZE_FAILED: &str = "Couldn’t resize the terminal.";

pub fn more_tabs(hidden: usize) -> String {
    format!("{hidden} more")
}

pub const AUDIT_PROBLEMS: &str = "The agent should fix these problems in the audit.";
pub const NO_CHECKS: &str = "No checks stated";
pub const NO_OPEN_QUESTIONS: &str = "No open questions";
pub const TRY_AGAIN: &str = "Try again";
pub fn matches(count: usize) -> String {
    if count == 1 {
        "1 match".into()
    } else {
        format!("{count} matches")
    }
}
pub fn checks(met: usize, total: usize) -> String {
    if total == 0 {
        NO_CHECKS.into()
    } else {
        format!("{met} of {total} met")
    }
}

pub const SETTINGS_OFFLINE: &str =
    "Disconnected. Your edits are still here. Waiting for the workbench to reconnect.";
pub const SETTINGS_CONFLICT: &str =
    "These settings changed elsewhere. Reload before editing again.";

pub const INTERRUPTED: &str = "The workbench request was interrupted. Check the current selection.";
pub const RESUME_DRAFT: &str =
    "Reconnect this draft to verify that it still belongs to this window.";

pub const DISCARD_SETTINGS: &str = "Discard unsaved settings?";
pub const DISCARD_DETAIL: &str = "Your changes in this window will be lost.";
pub const DISCARD: &str = "Discard";
pub const KEEP_EDITING: &str = "Keep editing";
pub const SWITCH_SESSION: &str = "Switch session";

pub const NEW_SESSION: &str = "New session";
pub const MAIN_MENU: &str = "Main menu";
pub const NO_SESSIONS: &str = "No sessions yet";
pub const NO_MATCHING_SESSIONS: &str = "No matching sessions";
pub const SEARCH_SESSIONS: &str = "Search sessions";
pub const SESSION_RESULTS: &str = "Session results";
pub const MOVE_DOCUMENTS: &str = "Move documents";
pub const WELCOME: &str = "Welcome to qrouton";
pub const SWITCH_GUIDED: &str = "Switch to guided";
pub const REPOSITORIES: &str = "Repositories";
pub const ADD_REPOSITORIES: &str = "Add repositories";
pub const CHECK_CREATION: &str = "Checking session creation";
pub const SESSION_SAVED: &str = "Session saved";
pub const ADDING_REPOSITORIES: &str = "Adding repositories";
pub const CREATING_SESSION: &str = "Creating session";
pub const LOADING: &str = "Loading…";
pub const CLOSE: &str = "Close";
pub const CANCEL: &str = "Cancel";
pub const CHECK_AGAIN: &str = "Check again";
pub const BACK: &str = "Back";
pub const NEXT: &str = "Next";
pub const PREVIOUS: &str = "Previous";
pub const REFRESH: &str = "Refresh";
pub const GITHUB_SETTINGS: &str = "GitHub settings";
pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const COPIED: &str = "Copied";

/// A release as people say it, so 1.8.0 is 1.8.
fn spoken(version: &str) -> &str {
    match version.strip_suffix(".0") {
        Some(short) if short.contains('.') => short,
        _ => version,
    }
}
pub fn update_to(version: &str) -> String {
    format!("Update to {}", spoken(version))
}
pub fn release_out(version: &str) -> String {
    format!("qrouton {} is out", spoken(version))
}
pub fn update_command(running: &str) -> String {
    format!("You have {}. Run this in a terminal:", spoken(running))
}
pub const UPDATE: &str = "Update qrouton";
pub const UPDATE_DOWNLOADED: &str =
    "If you downloaded qrouton yourself, get the new one from GitHub.";
pub const OPEN_RELEASE_PAGE: &str = "Open release page";

// Catches 1.8.0 shown in full, and 1.10 or 2.0 cut to another version.
#[test]
fn a_release_drops_only_a_zero_patch() {
    for (version, short) in [
        ("1.8.0", "1.8"),
        ("1.8.1", "1.8.1"),
        ("1.10.0", "1.10"),
        ("2.0.0", "2.0"),
        ("2.0", "2.0"),
        ("3", "3"),
    ] {
        assert_eq!(spoken(version), short);
    }
}
pub const SAVE_AGAIN: &str = "Save again";
pub const SAVED: &str = "Saved";
pub const NOT_SAVED: &str = "Not saved";
pub const NOT_NEEDED: &str = "Not needed";
pub const DECIDED: &str = "Decided";
pub const DISCARD_ANSWERS: &str = "Discard all unsaved answers?";
pub const DISCARD_ANSWERS_DETAIL: &str = "Includes other sessions’ drafts.";
pub const DISCARD_QUIT: &str = "Discard and quit";
pub const DISCARD_CLOSE: &str = "Discard and close";
pub const DISCARD_SWITCH: &str = "Discard and switch";
pub const DISCARD_RESTART: &str = "Discard and restart";
pub const CONFIRM_SEND: &str = "Send and press Enter?";
pub const TAKE_AND_SEND_DETAIL: &str = "This takes control of the provider terminal and submits any unfinished input. Clear any terminal draft first.";
pub const SEND_DETAIL: &str = "This submits any unfinished input. Clear any terminal draft first.";
pub const SEND: &str = "Send";
pub const STOP_DETAIL: &str =
    "The process in this terminal will stop. The session and other tabs stay open.";
pub const STOP_AND_CLOSE: &str = "Stop and close";
pub const KEEP_OPEN: &str = "Keep open";
pub const CHECKING_CHANGES: &str = "Checking for uncommitted files…";
pub const NO_CHANGES: &str = "No uncommitted changes.";
pub const CHANGES_LOST: &str = "Uncommitted changes will be lost";
pub const CHANGES_UNKNOWN: &str =
    "Couldn’t check for uncommitted files. Any that are there will be lost.";
pub const SESSION_CHANGED: &str = "The session changed, so nothing was deleted.";
pub fn changes_found(repositories: &[String]) -> String {
    let subject = match repositories {
        [one] => format!("{one} has"),
        many => format!("{} repositories have", many.len()),
    };
    format!("{subject} uncommitted changes, so nothing was deleted.")
}
pub mod clean_up {
    pub const CLEAN_UP: &str = "Clean up";
    pub const LOSE_THEM: &str = "Clean up and lose them";
    pub const CLEANING: &str = "Cleaning up…";
    pub const KEEP_IT: &str = "Keep it";
    pub const DETAIL: &str =
        "Its worktrees and session files will be deleted. Commits, branches and documents stay.";
    pub const LOST: &str =
        "The connection was lost. This closes once the session is known to be gone.";
    pub const UNHEARD: &str =
        "The connection was lost before it finished, and the session is still here.";

    pub fn failed(name: &str) -> String {
        format!("Couldn’t clean up {name}")
    }

    /// Groups thousands, as in 1,204.
    fn grouped(count: i32) -> String {
        let digits = count.to_string();
        let mut text = String::new();
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                text.push(',');
            }
            text.push(digit);
        }
        text
    }

    pub fn files(count: i32) -> String {
        format!(
            "{} {}",
            grouped(count),
            if count == 1 { "file" } else { "files" }
        )
    }

    pub fn files_lost(count: i32) -> String {
        let files = files(count);
        files.replacen(' ', " uncommitted ", 1) + " will be lost"
    }

    pub fn and_more(count: i32) -> String {
        format!("and {} more", grouped(count))
    }

    pub fn unchecked(names: &[String]) -> String {
        let names = match names {
            [rest @ .., last] if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
            names => names.concat(),
        };
        format!(
            "Couldn’t check all of {names} for uncommitted files. Any that are there will be lost."
        )
    }
}
pub const COPY_DRAFT: &str = "Copy it";
pub const DISCARD_DRAFT: &str = "Discard it";
pub const REAPPLY: &str = "Reapply";
pub const DOCUMENT_CHANGED: &str = "The document changed.";
pub const ITEM_CHANGED: &str = "This item changed.";
pub const ITEM_REMOVED: &str = "This item was removed.";
pub const LOST_FINDING: &str = "A finding you decided was removed";
pub const LOST_NOTE: &str = "A finding with a note was removed";
pub const TASK_GONE: &str = "The agent changed or removed an item while you were editing it";
/// A heading for the answers whose questions are gone, and what became of them.
pub fn lost_answers(count: usize) -> (String, String) {
    let (heading, questions) = match count {
        1 => ("1 answer has lost its question".into(), "it"),
        many => (format!("{many} answers have lost their questions"), "them"),
    };
    let detail = format!(
        "The agent renamed or removed {questions} while you were answering. \
         Your words are kept until you discard them."
    );
    (heading, detail)
}
pub fn agent_phase(phase: &str) -> String {
    format!("Agent is on phase {phase}")
}
pub const OPEN_IN_EDITOR: &str = "Open in your editor";
pub const NOTHING_TO_FIX: &str = "Nothing to fix";
pub const SHOW_DETAILS: &str = "Why it was flagged";
pub const HIDE_DETAILS: &str = "Hide details";
pub const UNAVAILABLE: &str = "Unavailable";
pub const FOLLOW: &str = "Follow";
pub const MORE_TABS: &str = "More tabs";
pub const NO_MATCHES: &str = "No matches";
pub const FIND_MATCHES: &str = "Find matches";
pub const PREVIOUS_MATCH: &str = "Previous match";
pub const NEXT_MATCH: &str = "Next match";
pub const CLOSE_FIND: &str = "Close Find";
pub const CLOSE_WINDOW: &str = "Close window";
pub const MINIMIZE: &str = "Minimize";
pub const RESTORE: &str = "Restore";
pub const MAXIMIZE: &str = "Maximize";
pub const SETTINGS: &str = "Settings";
pub const SESSIONS_FOLDER: &str = "Sessions folder";
pub const THOUGHTS_FOLDER: &str = "Thoughts folder";
pub const USE_DEFAULT_FOLDER: &str = "Use the default folder";
pub const ORG_NAME: &str = "Org or account name";
pub const ADD_ANOTHER: &str = "Add another…";
pub const FIRST_SESSION: &str = "Start your first session";
pub fn signed_in_to_github(login: &str) -> String {
    format!("Signed in to GitHub as {login}")
}
pub fn repositories(count: i32) -> String {
    if count == 1 {
        "1 repository".into()
    } else {
        format!("{count} repositories")
    }
}
/// What stops first run listing accounts, how to fix it, and the command that does.
pub fn setup_github(
    status: &qrouton_rpc::v1::GitHubStatus,
    machine: &Machine,
) -> (String, String, Option<&'static str>) {
    if status.check.is_empty() && status.state == "signed-out" {
        return (
            "You’re not signed in to GitHub".into(),
            repair("Run this in a terminal, then check again.".into(), machine),
            Some("gh auth login"),
        );
    }
    let source = if status.state == "cli" {
        prefs::CLI
    } else {
        &status.variable
    };
    prefs::github_repair(status, source, machine)
}
pub const CHECKING_GITHUB: &str = "Checking GitHub…";
pub const OPEN_CONFIG: &str = "Open config.json";
pub const SETTINGS_EDITOR: &str = "Open files in";
pub const INTERFACE_SIZE: &str = "Interface size";
pub const CHIME: &str = "Chime when an agent is waiting for you";
pub const CHIME_HINT: &str = "Stays quiet for the session you’re looking at.";
pub const START_COMMANDS: &str = "Start commands";
pub const START_COMMANDS_HINT: &str =
    "JSON overrides for new agents. Leave empty to use the built-in commands.";
pub const SHOW_REPOS_FROM: &str = "Show repositories from";
pub const START_FROM_ISSUE: &str = "Start a session from an issue";
pub const REPLACE_ENTRY: &str = "Replace entry";
pub const DEFAULT_THOUGHTS_FOLDER: &str = "Default thoughts folder";
pub const MEANING: &str = "Meaning";
pub const COLOUR: &str = "Colour";
pub const SYMBOL: &str = "Symbol";
pub const REMOVE: &str = "Remove";
pub const UNDO: &str = "Undo";
pub const FOLDER_UNUSABLE: &str = "Couldn’t use this folder. Enter a UTF-8 path.";
pub const RESTART_FOLDERS: &str = "Saved. qrouton uses the new folder after a restart";
pub const RESTART_HINT: &str = "Finish or unload running agents and shells first.";
pub const RESTART_ENDS_DRAFT: &str =
    "A restart would end the session you are making. Create or cancel it first.";

pub const DIAGRAM_FAILED: &str = "Couldn’t display the diagram.";

pub const SESSION_NAME: &str = "Name, or a ticket link";
pub const DESCRIPTION: &str = "Description";
pub const BRANCH: &str = "Branch";
pub const SEARCH_REPOS: &str = "Search repositories";
pub const ALL_ORGS: &str = "All organisations";
pub const NO_ORGS: &str = "No organisations";
pub const REFRESH_REPOS: &str = "Refresh repositories";
pub const REFRESHING: &str = "Refreshing…";
pub const NO_REPOS: &str = "No cached repositories. Add an organisation in Settings or refresh.";
pub const REPOS: &str = "Repositories";
pub const HELD: &str = "In this session";
pub const EDIT_REPO: &str = "Edit";
pub const READ_ONLY: &str = "Read only";
pub const DEFAULT_BASE: &str = "Base";
pub const FINDING_BRANCHES: &str = "Looking for branches…";
pub const NO_BRANCHES: &str = "No branches found";
pub const CHOOSE_REPO: &str = "Choose a repository";
pub const ISSUE_REPO: &str = "Repository of the issue";
pub const WHAT: &str = "What are you working on?";
pub const WHO: &str = "Who runs it, and how?";
pub const CHOOSE_AGENT: &str = "Choose an agent";
pub const CREATE: &str = "Create session";
pub const NO_AGENTS: &str = "No supported coding agent found";
pub const NO_AGENTS_HINT: &str =
    "Install Claude Code, Codex, OpenCode or Antigravity, then check again.";
pub const NO_RUNNERS: &str = "No coding agent found. Install one and reopen New session.";
pub const GUIDED_DETAIL: &str = "Research, plan, then implement. You can read the plan first.";
pub const OPEN_DETAIL: &str = "No set workflow. You can switch to guided at any point.";
pub const SWITCH_DETAIL: &str = "The agent starts a new conversation with a summary of this one, then researches and plans before it changes anything.";
pub const SWITCH_WARNING: &str = "qrouton will send one line to the agent and press Enter. Send or clear any unfinished text there, and answer any question, first.";
pub const ASKING_AGENT: &str = "Asking the agent…";
pub const MAYBE_ASKED: &str =
    "The request may have been sent. Check the agent’s terminal before you try again.";
pub const NO_AGENT: &str = "The agent isn’t running. Reload the session, then try again.";
pub const WRITING_SUMMARY: &str = "Writing a summary…";
pub const SWITCHING: &str = "Switching…";
pub const TICKET_FROM: &str = "Or enter a ticket number from";
pub const LINEAR: &str = "Linear";
pub const GITHUB: &str = "GitHub";
pub const LOAD_TICKET: &str = "Load ticket";
pub const LOAD: &str = "Load";
pub const CLEAR_TICKET: &str = "Remove ticket";
pub const AS_NAME: &str = "Use name";
pub const LINEAR_EXAMPLE: &str = "LSX-123";
pub const GITHUB_EXAMPLE: &str = "#123";
pub const CHANGE_BRANCH: &str = "Change";
pub const CHECKING_OUT: &str = "Checking out";
pub const CLONING: &str = "Cloning";
pub const READY: &str = "Ready";
pub const WAITING: &str = "Waiting";
pub const STOP_ADDING: &str = "Stop adding";
pub const WAIT_WINDOW: &str = "The window will close when creation finishes.";
pub const RECONNECT_DRAFT: &str = "Reconnect draft";
pub const MANAGE_ACCOUNTS: &str = "Manage accounts";
pub const ACCOUNT_DELETED: &str = "That account was deleted. Check who runs this.";
pub const UNKNOWN_SIGN_IN: &str = "Sign-in unknown";
pub const SIGNED_IN: &str = "Signed in";
pub const SIGNED_OUT: &str = "Signed out";
pub const FINISH_BRANCH: &str = "Done";
pub fn load_from(key: &str, source: &str) -> String {
    format!("Load {key} from {source}")
}
pub fn filled_from(source: &str) -> String {
    format!("Filled in from {source}")
}
pub fn remove_pick(id: &str) -> String {
    format!("Remove {id}")
}
pub fn base_for(id: &str, branch: &str) -> String {
    format!("Base branch for {id}, {branch}")
}
pub fn picked_count(n: usize) -> String {
    format!("{n} picked")
}
pub fn picked_names(count: &str, names: &str) -> String {
    format!("{count}: {names}")
}
pub fn cloning(percent: i32) -> String {
    format!("{CLONING}, {percent}%")
}
pub fn access_to(id: &str) -> String {
    format!("Access to {id}")
}
pub fn role_for(id: &str, editing: bool) -> String {
    if editing {
        format!("{id} · Edit. Press for read only.")
    } else {
        format!("{id} · Read only. Press to allow editing.")
    }
}
pub fn read_only_owner(org: &str) -> String {
    format!("{org}, read only")
}
pub fn from_base(base: &str) -> String {
    format!("from {base}")
}

pub const GUIDED: &str = "Guided";
pub const OPEN_ENDED: &str = "Open-ended";
pub(crate) mod restart {
    use super::spoken;

    pub const KEY: &str = "Restart to finish updating";
    pub const MENU: &str = "Restart to Finish Updating…";
    pub const QUESTION: &str = "Restart to finish updating?";
    pub const RUNNING_NOW: &str = "Running now";
    pub const CHECKING: &str = "Checking what is running…";
    pub const UNCHECKED: &str =
        "Couldn’t check what is running. Every agent, shell and command will be stopped.";
    pub const NOW: &str = "Restart now";
    pub const LATER: &str = "Later";
    pub const FINISHING: &str = "Finishing the update";
    pub const NOT_RESTARTED: &str = "qrouton didn’t restart";
    pub const UNSURE: &str = "The restart may not have finished";
    pub const UNSURE_DETAIL: &str = "It ended without a result, so agents may have been stopped.";
    pub const UNCONFIRMED: &str = "The restart finished, but some sessions may not have reopened.";
    pub const WORKING: &str = "Working";
    pub const NEEDS_YOU: &str = "Needs you";
    pub const NOT_WORKING: &str = "Not working";
    pub const NO_AGENT: &str = "No agent";

    fn version(installed: &str) -> &str {
        if installed.is_empty() {
            "A new version"
        } else {
            spoken(installed)
        }
    }
    fn still(running: &str) -> &str {
        if running.is_empty() {
            "an older one"
        } else {
            spoken(running)
        }
    }
    pub fn installed(version_: &str) -> String {
        format!("{} is installed", version(version_))
    }
    /// The key's name where there is no room for the line above it.
    pub fn key(installed_: &str) -> String {
        format!("{}. {KEY}", installed(installed_))
    }
    pub fn versions(installed_: &str, running: &str) -> String {
        format!(
            "{}, but qrouton is still running {}.",
            installed(installed_),
            still(running)
        )
    }
    pub fn didnt_start(installed: &str) -> String {
        format!("{} didn’t start", version(installed))
    }
    pub fn nothing_stopped(running: &str) -> String {
        format!(
            "qrouton is still running {}, and nothing was stopped.",
            still(running)
        )
    }
    pub fn starting(installed: &str) -> String {
        let version = if installed.is_empty() {
            "the new version"
        } else {
            spoken(installed)
        };
        format!("Starting {version}. Your sessions reopen by themselves.")
    }
    pub fn not_reopened(session: &str, reason: &str) -> String {
        if reason.is_empty() {
            format!("“{session}” did not reopen")
        } else {
            format!("“{session}” did not reopen: {reason}")
        }
    }
    pub fn no_window(reason: &str) -> String {
        format!("qrouton restarted, but the new window didn’t open. {reason}")
    }

    fn counted(n: i32, one: &str) -> String {
        format!("{n} {one}{}", if n == 1 { "" } else { "s" })
    }
    pub fn agents(n: i32) -> String {
        counted(n, "agent")
    }
    /// First in a list the number is a digit, and after that one shell is “a shell”.
    pub fn shells(n: i32, first: bool) -> String {
        if n == 1 && !first {
            "a shell".into()
        } else {
            counted(n, "shell")
        }
    }

    /// What happens to the agents, split where its emphasis ends.
    pub fn agents_stop(agents: i32, sessions: i32, working: i32) -> Option<(String, String)> {
        if agents == 0 {
            return None;
        }
        let left = if sessions == 1 { "it" } else { "they" };
        let mut rest = if agents == sessions {
            format!(", and will reopen where {left} left off.")
        } else {
            let whose = if sessions == 1 {
                "session".to_owned()
            } else {
                format!("{sessions} sessions")
            };
            format!(". Their {whose} will reopen where {left} left off.")
        };
        rest.push_str(&match (agents, working) {
            (_, 0) => String::new(),
            (1, _) => {
                " It will wait for you to continue. What it is doing right now is cut off.".into()
            }
            (_, 1) => " The one that was working will wait for you to continue. What it is doing right now is cut off.".into(),
            (_, n) => format!(" Those that were working will wait for you to continue. What {n} of them are doing right now is cut off."),
        });
        Some((format!("{} will be stopped", self::agents(agents)), rest))
    }

    /// What happens to the tabs, split where its emphasis ends.
    pub fn tabs_close(shells: i32, commands: i32) -> Option<(String, &'static str)> {
        let what = match (shells, commands) {
            (0, 0) => return None,
            (n, 0) => counted(n, "shell"),
            (0, n) => counted(n, "command"),
            (a, b) => format!("{} shells and commands", a + b),
        };
        Some((format!("{what} will close"), ", and won’t come back."))
    }

    // Catches a wrong singular, helpers counted as sessions, a promise that an agent
    // goes on working, and a line that counts nothing.
    #[test]
    fn the_consequences_count_only_what_is_there() {
        let said = |line: Option<(String, String)>| line.map(|(bold, rest)| bold + &rest);
        for ((agents, sessions, working), want) in [
            (
                (12, 12, 0),
                "12 agents will be stopped, and will reopen where they left off.",
            ),
            (
                (1, 1, 0),
                "1 agent will be stopped, and will reopen where it left off.",
            ),
            (
                (12, 9, 0),
                "12 agents will be stopped. Their 9 sessions will reopen where they left off.",
            ),
            (
                (3, 1, 0),
                "3 agents will be stopped. Their session will reopen where it left off.",
            ),
            (
                (12, 9, 8),
                "12 agents will be stopped. Their 9 sessions will reopen where they left off. Those that were working will wait for you to continue. What 8 of them are doing right now is cut off.",
            ),
            (
                (4, 4, 1),
                "4 agents will be stopped, and will reopen where they left off. The one that was working will wait for you to continue. What it is doing right now is cut off.",
            ),
            (
                (1, 1, 1),
                "1 agent will be stopped, and will reopen where it left off. It will wait for you to continue. What it is doing right now is cut off.",
            ),
        ] {
            assert_eq!(
                said(agents_stop(agents, sessions, working)).as_deref(),
                Some(want)
            );
        }
        assert_eq!(agents_stop(0, 0, 0), None);
        for ((shells, commands), want) in [
            (
                (3, 2),
                "5 shells and commands will close, and won’t come back.",
            ),
            (
                (1, 1),
                "2 shells and commands will close, and won’t come back.",
            ),
            ((1, 0), "1 shell will close, and won’t come back."),
            ((2, 0), "2 shells will close, and won’t come back."),
            ((0, 1), "1 command will close, and won’t come back."),
            ((0, 4), "4 commands will close, and won’t come back."),
        ] {
            let line = tabs_close(shells, commands).map(|(bold, rest)| bold + rest);
            assert_eq!(line.as_deref(), Some(want));
        }
        assert_eq!(tabs_close(0, 0), None);
    }
}
pub(crate) mod machines {
    pub const NAME: &str = "Machines";
    pub const INTRO: &str = "Work with the sessions on another computer, over ssh. Connecting swaps this window for one that shows that machine.";
    pub const HERE: &str = "This computer";
    pub const THIS_WINDOW: &str = "This window";
    pub const CONNECT: &str = "Connect";
    pub const ANOTHER: &str = "Another machine";
    /// The hint, and where the command is in it.
    pub fn another_hint() -> (String, std::ops::Range<usize>) {
        const BEFORE: &str = "Any name ssh accepts. Run ";
        (
            format!("{BEFORE}{POSSESS} there first."),
            BEFORE.len()..BEFORE.len() + POSSESS.len(),
        )
    }
    pub const EXAMPLE: &str = "forge";
    pub const ANSWER: &str = "Answer";
    pub const CONTINUE: &str = "Continue";
    pub const NOT_KEPT: &str = "This goes straight to ssh. qrouton doesn’t keep it.";
    pub const RUN_THERE: &str = "Run this there, then try again.";
    pub const POSSESS: &str = "qrouton possess";
    pub const MENU: &str = "Machines…";
    pub const USE_HERE: &str = "Use this computer";
    pub const TRY_NOW: &str = "Try now";
    pub const NEEDS_ANSWER: &str = "ssh needs an answer";
    pub const TRYING: &str = "Trying again.";
    pub const STOPPED: &str =
        "qrouton has stopped trying, because servers block an address that keeps failing.";
    pub const UPGRADE_LOWER: &str =
        "The two can’t talk to each other. Upgrade the one with the lower number.";
    pub const UPGRADE_OLDER: &str = "The two can’t talk to each other. Upgrade the older one.";
    pub const NO_WINDOW: &str = "Couldn’t open a window on this computer";
    pub const FINISH_SESSION: &str = "Finish or close New session first.";
    pub const ALREADY_OPENING: &str = "Another window is already opening.";
    pub const STOPPED_ASKING: &str = "That stopped while Settings had a question. Try again.";
    pub const ANSWER_FIRST: &str = "Answer the question in this window first.";
    pub const DISCARD_SESSION: &str = "Discard the unfinished new session?";
    pub const DISCARD_SESSION_DETAIL: &str = "It can’t be finished until the connection is back.";
    pub fn connect_to(name: &str) -> String {
        format!("Connect to {name}")
    }
    pub fn forget(host: &str) -> String {
        format!("Forget {host}")
    }
    pub fn settings_of(host: &str) -> String {
        format!("These are {host}’s settings")
    }
    pub fn first_time(host: &str) -> String {
        format!(
            "This computer hasn’t connected to {host} before. Trust it only if the fingerprint is the one you expect."
        )
    }
    pub fn trust(host: &str) -> String {
        format!("Trust {host}")
    }
    pub fn opened(host: Option<&str>) -> String {
        let whose = host.map_or_else(|| "this computer’s".into(), |host| format!("{host}’s"));
        format!("Open. This window closes and {whose} takes its place.")
    }
    pub fn lost(host: &str) -> String {
        format!("Lost the connection to {host}")
    }
    pub fn unreachable(host: &str) -> String {
        format!("Couldn’t reach {host}")
    }
    pub fn refused(host: &str) -> String {
        format!("{host} turned down the sign-in")
    }
    pub fn host_key(host: &str) -> String {
        format!("ssh couldn’t confirm that this is {host}")
    }
    pub fn not_running(host: &str) -> String {
        format!("qrouton isn’t running on {host}")
    }
    pub fn not_found(host: &str) -> String {
        format!("Couldn’t find qrouton on {host}")
    }
    pub fn version(host: &str) -> String {
        format!("{host} has a different version")
    }
    pub fn no_window(host: &str) -> String {
        format!("Couldn’t open a window on {host}")
    }
    pub fn not_connected(host: &str) -> String {
        format!("Couldn’t connect to {host}")
    }
    pub fn out_of_reach(host: &str) -> String {
        format!("{host} is out of reach")
    }
    pub fn connecting_to(host: &str) -> String {
        format!("Connecting to {host}")
    }
    pub fn agents_work(host: &str) -> String {
        format!("Agents on {host} keep working.")
    }
    /// The two builds in a column of their own.
    pub fn builds(host: &str, theirs: &str, ours: &str) -> String {
        const HERE: &str = "this computer";
        let width = HERE.len().max(host.chars().count());
        format!("{host:width$}  {theirs}\n{HERE:width$}  {ours}")
    }
}
pub(crate) mod prefs {
    pub const CHOOSE_SESSIONS: &str = "Choose sessions";
    pub const LEAVE: &str = "Leave them";
    pub const PAGE_NAMES: [&str; 6] = [
        "General",
        "Agents",
        "Connections",
        "Folders and search",
        super::machines::NAME,
        "Stickers",
    ];
    pub const ATTENTION: &str = "Needs attention";
    pub const PAGE_PICKER: &str = "Settings page";
    pub const CLOSE_SETTINGS: &str = "Close Settings";
    pub const SAVING: &str = "Saving…";
    pub const LOADING: &str = "Loading settings…";
    pub const NOT_SAVED: &str = "Couldn’t save this";
    pub const SAVE_AGAIN: &str = "Save again";
    pub const UNCONFIRMED: &str = "Couldn’t confirm that this was saved.";
    pub const KEEPS_CHANGING: &str = "These settings keep changing elsewhere.";
    pub const REMOVED_ELSEWHERE: &str = "This was removed elsewhere. Yours isn’t saved.";
    pub fn not_saved(reason: &str) -> String {
        sentence(NOT_SAVED, reason)
    }
    /// The daemon begins its reason with a field's name in config.json, which means nothing here.
    fn sentence(lead: &str, reason: &str) -> String {
        let reason = match reason.split_once(": ") {
            Some((field, rest)) if !field.contains(' ') => rest,
            _ => reason,
        };
        let reason = reason.trim().trim_end_matches('.');
        let mut letters = reason.chars();
        match letters.next() {
            Some(first) => format!("{lead}. {}{}.", first.to_uppercase(), letters.as_str()),
            None => format!("{lead}."),
        }
    }
    pub fn changed_elsewhere(value: &str) -> String {
        if value.is_empty() {
            "This changed elsewhere. Yours isn’t saved.".into()
        } else {
            format!("This changed elsewhere to “{value}”. Yours isn’t saved.")
        }
    }
    pub fn removed(name: &str) -> String {
        format!("Removed {name}")
    }
    pub fn not_removed(name: &str, reason: &str) -> String {
        sentence(&format!("Couldn’t remove {name}"), reason)
    }
    /// What stops a restart, if anything does.
    pub fn running_now(agents: i32, shells: i32, commands: i32) -> Option<String> {
        let counts = [(agents, "agent"), (shells, "shell"), (commands, "command")];
        let mut parts: Vec<_> = counts
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}{}", if *n == 1 { "" } else { "s" }))
            .collect();
        let last = parts.pop()?;
        let (are, them) = if agents + shells + commands == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        let all = if parts.is_empty() {
            last
        } else {
            format!("{} and {last}", parts.join(", "))
        };
        Some(format!(
            "{all} {are} running. Finish or unload {them} first."
        ))
    }
    pub const UNTITLED: &str = "Untitled";
    pub const WHAT_IT_MEANS: &str = "What it means";
    pub const RESTART: &str = "Restart";
    pub const FILES: &str = "Files";
    pub const DISPLAY: &str = "Display";
    pub const SOUND: &str = "Sound";
    pub const EDITOR_HINT: &str = "Used when you open a file from a plan, spec or diff.";
    pub const COMMAND: &str = "Command";
    pub const COMMAND_HINT: &str =
        "{path} is the file and is required. {line} is the line to jump to.";
    pub const COMMAND_ERROR: &str = "Use {path} exactly once and close any open quotes.";
    pub const EDITORS: [(&str, &str); 7] = [
        ("Your $VISUAL or $EDITOR", ""),
        ("Neovim", "nvim +{line} {path}"),
        ("Zed", "zed {path}:{line}"),
        ("VS Code", "code -g {path}:{line}"),
        ("Cursor", "cursor -g {path}:{line}"),
        ("Sublime Text", "subl {path}:{line}"),
        ("Another command", ""),
    ];
    pub const ZOOM_HINT: &str = if cfg!(target_os = "macos") {
        "⌘+ and ⌘− change this from anywhere."
    } else {
        "Ctrl+ and Ctrl− change this from anywhere."
    };
    pub const SMALLER: &str = "Decrease interface size";
    pub const LARGER: &str = "Increase interface size";
    pub const DEFAULT: &str = "Default";
    pub const CHECKING: &str = "Checking…";
    pub const UNKNOWN: &str = "Can’t tell if it’s signed in";
    pub const SIGNED_IN: &str = "Signed in";
    pub const SIGNED_OUT: &str = "Signed out";
    pub const USUAL: &str = "Your usual sign-in";
    pub const DEFAULT_COMMAND: &str = "Default start command";
    pub const CUSTOM_COMMAND: &str = "Custom start command";
    pub const RESET: &str = "Reset";
    pub const START: &str = "Start command";
    pub const ADVANCED: &str = "Advanced commands (JSON)";
    pub const ARGS_ERROR: &str = "Enter a command and close any open quotes.";
    pub const JSON_ERROR: &str = "Use a JSON object with a list of arguments for each runner.";
    pub const MANAGE: &str =
        "Profile changes apply immediately. Sessions keep their original profile.";
    pub const DASHBOARD_LOGIN: &str = "Open a session to sign in.";
    pub const DRAFT_LOGIN: &str = "Create this session first, then sign in.";
    pub fn login_destination(slug: &str) -> String {
        format!("Sign in opens a tab in {slug}.")
    }
    pub const RESUME_PROFILE: &str = "Resume profile edit";
    pub const PROFILE_NAME: &str = "Profile name";
    pub const ADD_PROFILE: &str = "Add profile…";
    pub const PROFILE_MENU: &str = "More options";
    pub const RENAME: &str = "Rename";
    pub const SAVE_NAME: &str = "Save name";
    pub const DELETE: &str = "Delete…";
    pub const DELETE_PROFILE: &str = "Delete profile";
    pub const KEEP: &str = "Keep it";
    pub const LOGIN: &str = "Sign in";
    pub const LOGIN_AGAIN: &str = "Sign in again";
    pub const SIGNING_IN: &str = "Signing in…";
    pub const PROFILE_LOCKED: &str = "The ID and folder stay the same when you rename a profile.";
    pub const NAME_ERROR: &str = "Enter a name that contains letters or numbers.";
    pub const PROFILE_FOLDER: &str = "Another folder on that machine";
    pub const FOLDER_ERROR: &str = "Couldn’t open this folder. Choose a different one.";
    pub const PROFILE_UNCERTAIN: &str =
        "Couldn’t confirm the change. Check the profiles before trying again.";
    pub const LOGIN_UNCERTAIN: &str =
        "Couldn’t follow the sign-in tab. Check again when you finish.";
    pub fn profile_action(action: &str, runner: &str, profile: &str) -> String {
        format!("{action} · {runner} · {profile}")
    }
    pub fn profile_id(id: &str) -> String {
        format!("Profile ID · {id}")
    }
    pub fn deleting(name: &str) -> String {
        format!("Delete the {name} profile?")
    }
    pub fn pinned(id: &str, count: i32, uncounted: bool) -> String {
        let note = if uncounted {
            "Couldn’t count the sessions using it. Any pinned sessions".into()
        } else if count == 0 {
            return format!(
                "No sessions use it. The folder, login and history stay. Profile ID · {id}"
            );
        } else if count == 1 {
            "One pinned session".into()
        } else {
            format!("{count} pinned sessions")
        };
        format!(
            "{note} won’t start until you add a profile with ID “{id}” and this folder again. The folder, login and history stay."
        )
    }
    pub fn signed_in(account: &str) -> String {
        if account.is_empty() {
            SIGNED_IN.into()
        } else {
            format!("{SIGNED_IN} as {account}")
        }
    }
    pub fn signed_out(account: &str) -> String {
        format!("{account} is signed out")
    }
    pub fn profiles_count(count: usize) -> String {
        format!("{count} profiles")
    }
    pub fn usage(count: i32, uncounted: bool) -> String {
        if uncounted {
            "Session count unavailable".into()
        } else if count == 1 {
            "1 session".into()
        } else {
            format!("{count} sessions")
        }
    }
    pub const GITHUB: &str = "GitHub";
    pub const CLI: &str = "the GitHub CLI";
    pub fn through(source: &str) -> String {
        format!("Through {source}")
    }
    pub fn github_repair(
        status: &qrouton_rpc::v1::GitHubStatus,
        source: &str,
        machine: &super::Machine,
    ) -> (String, String, Option<&'static str>) {
        let here = machine.here().is_some();
        let (title, hint, command) = match (status.check.as_str(),status.state.as_str()){
            ("rejected","cli")=>("GitHub rejected the CLI token".into(),"Refresh your sign-in in a terminal.".into(),Some("gh auth refresh")),
            ("rejected",_) =>(format!("GitHub rejected the token from {source}"),format!("Update {source} and restart qrouton, or sign in with the GitHub CLI."),Some("gh auth login")),
            ("unreachable",_)=>("Couldn’t reach GitHub".into(),format!("Check your connection to verify the token from {source}."),None),
            (_,"missing")=>("The GitHub CLI isn’t installed".into(),"Install it, then run gh auth login in a terminal.".into(),Some(if here && cfg!(target_os="macos"){"brew install gh"}else{"https://cli.github.com/"})),
            (_,"signed-out")=>("The GitHub CLI isn’t signed in".into(),"Sign in once in a terminal and qrouton uses the same account. The repository picker can’t list anything until then.".into(),Some("gh auth login")),
            _=>("Couldn’t check GitHub".into(),status.check.clone(),None)
        };
        let hint = if command.is_some() {
            super::repair(hint, machine)
        } else {
            hint
        };
        (title, hint, command)
    }
    pub const ADD: &str = "Add";
    pub const OWNER_ERROR: &str = "Enter one new organisation or account name.";
    pub const PINNED_OWNERS: &str =
        "Set by QROUTON_ORGS for this run. Changes are saved for later runs.";
    pub const OWNERS_HINT: &str = "Orgs and personal accounts the picker lists.";
    pub const LINEAR: &str = "Linear";
    pub const SHOW_CONFIG: &str = "Show config";
    pub const HIDE_CONFIG: &str = "Hide config";
    pub const INSTALL: &str = "Install";
    pub const INSTALLED: &str = "Installed";
    pub fn by_hand(path: &str) -> String {
        format!("To install it yourself, put this in {path}, and keep any other keys.")
    }
    pub const LINEAR_HINT: &str = "Adds qrouton under Work on issue in Linear’s desktop app.";
    pub const NAME: &str = "Name";
    pub const SHARED: &str = "Shared folder";
    pub const ORGS: &str = "Organisations, separated by commas";
    pub const PINNED: &str =
        "Set by QROUTON_ROOT for this run. A new choice is saved for later runs.";
    pub const FOLDER_HINT: &str = "A folder for each session, with a worktree for each repository.";
    pub const THOUGHTS_HINT: &str = "The repositories in a session decide where its documents are saved. Add a folder your team already syncs, and your teammates can read them too.";
    pub const RULE: &str = "If a session uses";
    pub const DESTINATION: &str = "Save its documents in";
    pub const MISSING_FOLDER: &str = "Folder missing";
    pub const SHARED_REQUIRED: &str = "Enter a name, organisations and a folder.";
    pub const CHOOSE: &str = "Choose…";
    pub const DONE: &str = "Done";
    pub const EDIT: &str = "Edit…";
    pub const FIND: &str = "Find…";
    pub const ADD_SHARED: &str = "Add shared folder…";
    pub fn only(orgs: &str) -> String {
        format!("Only {orgs} repositories")
    }
    pub const SEARCH_LABEL: &str = "Search";
    pub const SEARCH_HINT: &str =
        "Search past research, specs and plans by meaning, not exact words. Agents use it too.";
    pub const READY: &str = "Ready";
    pub const READY_HINT: &str = "Searches all your thoughts folders.";
    pub const ABSENT: &str = "Ollama isn’t installed";
    pub const ABSENT_HINT: &str = "Search matches exact words until you install and open it.";
    /// The script also works on a Mac, so it suits another machine of either kind.
    pub const fn ollama_install(here: bool) -> &'static str {
        if here && cfg!(target_os = "macos") {
            "brew install ollama"
        } else {
            "curl -fsSL https://ollama.com/install.sh | sh"
        }
    }
    pub const OLLAMA_PAGE: &str = "ollama.com/download";
    pub const OR_DOWNLOAD: &str = "Or download it from";
    pub const STOPPED: &str = "Ollama isn’t running";
    pub const STOPPED_HINT: &str = "Search matches exact words until you open the app or run this.";
    pub const MISSING_MODEL: &str = "Search model isn’t installed";
    pub const MISSING_HINT: &str = "Search matches exact words until you download it.";
    pub const PULLING: &str = "Downloading search model";
    pub const PULL_HINT: &str = "You can close Settings.";
    pub const FAILED: &str = "Download failed";
    pub const TRY_AGAIN: &str = "Try again";
    pub const DOWNLOAD: &str = "Download";
    pub fn bytes(completed: i32, total: i32) -> String {
        format!("{} of {} MB", completed / 1_000_000, total / 1_000_000)
    }
    pub const ADD_STICKER: &str = "Add sticker";
    pub const REMOVE_HINT: &str = "Removing a sticker takes it off any session that has it.";
    pub const STICKER_HINT: &str =
        "Click the top right corner of a session to cycle through these stickers in order.";
    pub const STICKER_ERROR: &str =
        "Give this sticker a meaning and a unique colour and symbol combination.";
}
pub mod bug_report {
    pub const CREATE: &str = "Create issue";
    pub const CREATING: &str = "Creating…";
    pub const CANCELLING: &str = "Cancelling…";
    pub const OPEN_ISSUE: &str = "Open issue";
    pub const MORE_BELOW: &str = "Scroll down to read the rest.";
    pub const WAIT: &str =
        "A bug report is being sent. Wait for its result before changing machine.";
    pub fn public_issue(repository: &str) -> String {
        format!("Opens a public issue in {repository}, from your GitHub account.")
    }
}

pub mod slides {
    pub const NAME: &str = "Slides";
    pub const VIDEO: &str = "Videos open outside qrouton";
    pub const VIDEO_THERE: &str = "The video is on another machine, so it can’t play here.";
    pub const PLAY: &str = "Open in your video player";
    pub const FOREIGN: &str = "This can’t be shown on a slide.";
    pub const LOADING: &str = "Loading…";
    pub const REMOTE: &str = "Pictures from the web aren’t loaded. Save this one beside the deck.";
    pub const OUTSIDE: &str = "Use a path that starts from the deck’s folder.";
    pub const OUTSIDE_SVG: &str = "This drawing uses another file, which isn’t loaded.";
    pub const TOO_LONG: &str = "This slide is too long. The end is cut off.";
    pub const SMALL_DIAGRAM: &str =
        "The text in this diagram is small. Use fewer boxes or split it.";
    pub const NO_REQUEST: &str = "Couldn’t request this diagram.";
    pub const NO_NOTE: &str = "No speaker note";
    pub const PRESENT: &str = "Present";
    pub const NO_PLAYER: &str = "Couldn’t open this video.";
    pub fn page(number: usize) -> String {
        format!("Slide {number}")
    }
    pub fn tile(number: usize, title: &str) -> String {
        format!("Slide {number}, {title}")
    }
    pub const PRESENTING: &str = "Presenting slides";
    pub const STOP: &str = "Stop presenting";
    pub const NOTES: &str = "Speaker notes";
    pub const CLOSE_NOTES: &str = "Close notes";
    pub const ELAPSED: &str = "Time since you started";
    pub const NEXT: &str = "Next";
    pub const LAST: &str = "Last slide";
    pub const NOT_A_DECK: &str = "This file is no longer a deck. Showing the last version.";
    pub const NO_DIAGRAM: &str = "This diagram couldn’t be drawn";
    pub const NOT_IN_NOTES: &str = "Pictures aren’t shown in notes.";
    /// `at` counts from 0.
    pub fn from(at: usize) -> String {
        match at {
            0 => "Full screen".into(),
            _ => format!("Full screen, from slide {}", at + 1),
        }
    }
    pub fn upcoming(title: &str) -> String {
        format!("{NEXT}, {title}")
    }
    pub fn no_notes(reason: impl std::fmt::Display) -> String {
        format!("Couldn’t open speaker notes. {reason}")
    }
}

// Catches a repair followed on this computer when it is the host that needs it.
#[test]
fn a_repair_in_a_remote_window_names_its_host() {
    let status = qrouton_rpc::v1::GitHubStatus {
        state: "signed-out".into(),
        ..Default::default()
    };
    let hint = |machine: Machine| prefs::github_repair(&status, prefs::CLI, &machine).1;
    assert!(hint(Machine::away("forge")).ends_with("Do this on forge."));
    assert!(!hint(Machine::default()).contains("Do this on"));
}
