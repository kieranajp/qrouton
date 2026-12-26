pub const USAGE: &str = "Use qrouton --desktop gpui to open the workbench.";
pub const TITLE: &str = "Qrouton";
pub const QUIT: &str = "Quit";
pub const SESSIONS: &str = "Sessions";
pub const DASHBOARD: &str = "Dashboard";
pub const PICK: &str = "Choose a saved session to resume its provider.";
pub const EMPTY: &str = "No sessions here.";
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
pub fn exit(code: i32) -> String {
    format!("Exited · {code}")
}
pub const ACTIVE_LABEL: &str = "Click to focus";

pub const NO_DASHBOARD: &str = "The workbench did not provide a session list.";
pub const READY_ERROR: &str = "Couldn’t acknowledge this window to the launcher.";
pub const UNSUPPORTED: &str =
    "This tab is available in Wails. Run qrouton --desktop wails to open it.";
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
