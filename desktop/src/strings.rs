pub const USAGE: &str = "Use qrouton --desktop gpui to open the workbench.";
pub const TITLE: &str = "Qrouton";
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

pub fn connection_error(error: &tonic::Status) -> String {
    if error.message() == NO_DAEMON {
        return NO_DAEMON.into();
    }
    format!(
        "{} Check the workbench or use qrouton --desktop wails.",
        error.message()
    )
}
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
pub const UNSUPPORTED: &str =
    "This tab is available in Wails. Run qrouton --desktop wails to open it.";
pub const BAD_LAUNCHER: &str = "Couldn’t verify the local Qrouton launcher or endpoint.";
pub const NO_DAEMON: &str = "No workbench found. Start qrouton --desktop gpui and retry.";
pub const REPLACED: &str =
    "The workbench restarted. Choose a session to reconnect. Pending input was discarded.";
pub const RESIZE_FAILED: &str = "Couldn’t resize the terminal.";

pub fn more_tabs(hidden: usize) -> String {
    format!("{hidden} more")
}

pub const NO_CHECKS: &str = "No checks stated";
pub const NO_OPEN_QUESTIONS: &str = "No open questions";
pub const TRY_AGAIN: &str = "Try again";
pub fn checks(met: usize, total: usize) -> String {
    if total == 0 {
        NO_CHECKS.into()
    } else {
        format!("{met} of {total} met")
    }
}

pub const SETTINGS_OFFLINE: &str =
    "Disconnected. Your edits are still here. Waiting for the workbench to reconnect.";
pub const SETTINGS_REPLACED: &str =
    "The workbench restarted. Copy any edits you need, then discard and reload before saving.";
pub const SETTINGS_UNCONFIRMED: &str =
    "Save could not be confirmed. Check your changes, then reload or save again.";
pub const SETTINGS_CONFLICT: &str =
    "These settings changed elsewhere. Reload before editing again.";
pub const SETTINGS_SAVED_REFRESH_FAILED: &str =
    "Settings were saved. Reload to see the latest values.";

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
pub const COPIED: &str = "Copied";
pub const SAVE_AGAIN: &str = "Save again";
pub const SAVED: &str = "Saved";
pub const DECIDED: &str = "Decided";
pub const DISCARD_ANSWERS: &str = "Discard all unsaved answers?";
pub const DISCARD_ANSWERS_DETAIL: &str = "Includes other sessions’ drafts.";
pub const DISCARD_QUIT: &str = "Discard and quit";
pub const DISCARD_CLOSE: &str = "Discard and close";
pub const CONFIRM_SEND: &str = "Send and press Enter?";
pub const TAKE_AND_SEND_DETAIL: &str = "This takes control of the provider terminal and submits any unfinished input. Clear any terminal draft first.";
pub const SEND_DETAIL: &str = "This submits any unfinished input. Clear any terminal draft first.";
pub const SEND: &str = "Send";
pub const STOP_DETAIL: &str =
    "The process in this terminal will stop. The session and other tabs stay open.";
pub const STOP_AND_CLOSE: &str = "Stop and close";
pub const KEEP_OPEN: &str = "Keep open";
pub const CHECKING_CHANGES: &str = "Checking for uncommitted changes…";
pub const NO_CHANGES: &str = "No uncommitted changes.";
pub const CHANGES_LOST: &str = "Uncommitted changes will be lost";
pub const COPY_DRAFT: &str = "Copy it";
pub const DISCARD_DRAFT: &str = "Discard it";
pub const REAPPLY: &str = "Reapply";
pub const DOCUMENT_CHANGED: &str = "The document changed.";
pub const ITEM_REMOVED: &str = "This item was removed.";
pub const ORPHAN_ANSWER: &str = "An answer lost its question";
pub const UNAVAILABLE: &str = "Unavailable";
pub const FOLLOW: &str = "Follow";
pub const ALL_TABS: &str = "All tabs and actions";
pub const MORE_TABS_FAILED: &str = "More tabs, including failed runs";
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
pub const CHECKING_GITHUB: &str = "Checking GitHub…";
pub const OPEN_CONFIG: &str = "Open config.json";
pub const SETTINGS_EDITOR: &str = "Open files in";
pub const SETTINGS_EDITOR_HINT: &str = "Include {path} in your command and optionally {line}.";
pub const INTERFACE_SIZE: &str = "Interface size";
pub const INTERFACE_SIZE_HINT: &str = "Zoom changes this window and its workbench.";
pub const CHIME: &str = "Chime when an agent is waiting for you";
pub const CHIME_HINT: &str = "Stays quiet for the session you’re looking at.";
pub const PROFILES_HINT: &str = "Choose a profile at session start or from its session menu. To manage accounts, run qrouton --desktop wails.";
pub const START_COMMANDS: &str = "Start commands";
pub const START_COMMANDS_HINT: &str =
    "JSON overrides for new agents. Leave empty to use the built-in commands.";
pub const SHOW_REPOS_FROM: &str = "Show repositories from";
pub const SHOW_REPOS_HINT: &str = "Separate organisations and accounts with commas.";
pub const PINNED_ACCOUNTS: &str = "An environment variable overrides these accounts.";
pub const START_FROM_ISSUE: &str = "Start a session from an issue";
pub const COPY_CONFIG: &str = "Copy config";
pub const REPLACE_ENTRY: &str = "Replace entry";
pub const PINNED_ROOT: &str = "An environment variable overrides the sessions folder.";
pub const ROOT_RESTART: &str = "Changing this folder takes effect after a restart.";
pub const SHARED_FOLDER_HINT: &str = "A session using only repositories from these organisations saves its documents in the shared folder.";
pub const ADD_SHARED_FOLDER: &str = "Add shared folder";
pub const DEFAULT_THOUGHTS_FOLDER: &str = "Default thoughts folder";
pub const SEARCH_HINT: &str = "Use Ollama to search past research, specs and plans by meaning.";
pub const SESSION_MARKS: &str = "Session marks";
pub const SESSION_MARKS_HINT: &str = "Click the sticker on a session to cycle through these in order. Removing one also removes it from sessions.";
pub const MEANING: &str = "Meaning";
pub const COLOUR: &str = "Colour";
pub const SYMBOL: &str = "Symbol";
pub const REMOVE: &str = "Remove";
pub const RESTART_FOLDERS: &str = "Restart to use the new folders";
pub const RESTART_HINT: &str = "Finish or unload running agents and shells first.";
pub const DISCARD_RELOAD: &str = "Discard and reload";
pub const SAVE_CHANGES: &str = "Save changes";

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
pub const CHOOSE_REPO: &str = "Choose repository";
pub const CHOOSE_ISSUE: &str = "Choose the GitHub issue repository";
pub const WHAT: &str = "What are you working on?";
pub const WHO: &str = "Who runs it, and how?";
pub const CHOOSE_AGENT: &str = "Choose an agent";
pub const CREATE: &str = "Create session";
pub const NO_RUNNERS: &str = "No coding agent found. Install one and reopen New session.";
pub const GUIDED_DETAIL: &str = "Research, plan, then implement. You can read the plan first.";
pub const OPEN_DETAIL: &str = "No set workflow. You can switch to guided at any point.";
pub const SWITCH_DETAIL: &str = "The agent starts a new conversation with a summary of this one, then researches and plans before it changes anything.";
pub const COPY_GUIDED: &str = "Copy the request and paste it into your conversation. The current agent writes a summary, then opens the repository picker. You can switch without adding repositories.";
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
pub const COPY_REQUEST: &str = "Copy request";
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
