pub const USAGE: &str = "Pass the absolute path to the trial’s private .grpc socket.";
pub const TITLE: &str = "Qrouton Trial";
pub const QUIT: &str = "Quit";
pub const SESSIONS: &str = "Sessions";
pub const DASHBOARD: &str = "Dashboard";
pub const PICK: &str = "Choose a session to see its tabs.";
pub const EMPTY: &str = "No sessions in this workbench.";
pub const CONNECTING: &str = "Connecting…";
pub const CONNECTED: &str = "Connected";
pub const OPENING: &str = "Opening session…";
pub const OFFLINE: &str = "Disconnected";
pub const RETRY: &str = "Retry";
pub const TIMEOUT: &str = "The workbench didn’t respond in time.";
pub const CLOSED: &str = "The workbench closed the connection.";
pub const WINDOW_ERROR: &str = "Could not open the trial window";
pub const RUNTIME_ERROR: &str = "Could not start the session worker";

pub fn connection_error(error: &tonic::Status) -> String {
    format!(
        "Check that the trial daemon is running. {}",
        error.message()
    )
}
