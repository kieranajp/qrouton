pub const USAGE: &str = "Use qrouton --desktop gpui to open the workbench.";
pub const TITLE: &str = "Qrouton";
pub const QUIT: &str = "Quit";
pub const SESSIONS: &str = "Sessions";
pub const DASHBOARD: &str = "Dashboard";
pub const PICK: &str = "Choose a saved session to resume its provider.";
pub const EMPTY: &str = "No sessions here. Create one with qrouton --desktop wails.";
pub const CONNECTING: &str = "Connecting…";
pub const CONNECTED: &str = "Connected";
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
pub const OBSERVER: &str = "Read only · Click to request control";
pub const DRIVER: &str = "Typing";
pub const CONVERSATION: &str = "Conversation";
pub const NEW_SHELL: &str = "New shell";
pub const MORE: &str = "More";
pub const KEEP_BESIDE: &str = "Keep beside another document";
pub const REMOVE_COMPARISON: &str = "Remove comparison";
pub const COPY_DOCUMENT: &str = "Copy document";
pub const COPY: &str = "Copy";
pub const PASTE: &str = "Paste";
pub const CLOSE_TAB: &str = "Close terminal";
pub const OVERVIEW_HINT: &str = "Open a shell to run commands beside the conversation.";
pub const CLOSE_MARK: &str = "×";
pub const BUSY: &str =
    "You can select and copy text. Typing and Paste require control of this terminal.";
pub fn exit(code: i32) -> String {
    format!("Exited · {code}")
}
pub const ACTIVE_LABEL: &str = "Click to focus";

pub const NO_DASHBOARD: &str = "The workbench did not provide a session list.";
pub const READY_ERROR: &str = "Couldn’t acknowledge this window to the launcher.";
pub const UNLOADED: &str = "This session is not loaded. Open it in Wails first.";
pub const NOT_RUNNING: &str = "No active provider. Open this session in Wails to start it.";
pub const IDLE: &str = "This terminal is not running. Use Wails to start it.";
pub const OBSERVING: &str = "Watching";
pub const TAKE: &str = "Take control";
pub const RELEASE: &str = "Release";
pub const ATTACH_HINT: &str =
    "Choose a loaded session to watch. Start other sessions with qrouton --desktop wails.";
pub const UNSUPPORTED: &str =
    "This tab is available in Wails. Run qrouton --desktop wails to open it.";
pub const IDLE_LABEL: &str = "Not running";
pub const FIXTURE: &str = "Disposable workbench";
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
