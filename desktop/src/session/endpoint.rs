use crate::strings;
use std::{
    ffi::OsString,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::PathBuf,
    process::Stdio,
};
use tokio::process::Command;
use tonic::Status;

pub struct Endpoint {
    socket: PathBuf,
    launcher: Option<PathBuf>,
    pub(super) notice: Option<String>,
}

impl From<PathBuf> for Endpoint {
    fn from(socket: PathBuf) -> Self {
        Self {
            socket,
            launcher: None,
            notice: None,
        }
    }
}

impl Endpoint {
    pub fn launched(socket: PathBuf, notice: Option<String>) -> std::io::Result<Self> {
        let launcher = std::env::current_exe()?.with_file_name("qrouton");
        Ok(Self {
            socket,
            launcher: Some(launcher),
            notice,
        })
    }

    pub(super) async fn resolve(&self, reconnect: bool) -> Result<PathBuf, Status> {
        let Some(bin) = self.launcher.as_ref().filter(|_| reconnect) else {
            return Ok(self.socket.clone());
        };
        let invalid = || Status::permission_denied(strings::BAD_LAUNCHER);
        let info = bin.symlink_metadata().map_err(|_| invalid())?;
        if !info.is_file()
            || info.mode() & 0o022 != 0
            || (info.uid() != 0 && info.uid() != unsafe { libc::getuid() })
        {
            return Err(invalid());
        }
        let output = Command::new(bin)
            .arg("--gpui-endpoint")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|_| invalid())?;
        if !output.status.success() {
            return Err(Status::unavailable(strings::NO_DAEMON));
        }
        let path = PathBuf::from(OsString::from_vec(output.stdout));
        if !path.is_absolute()
            || path.parent() != self.socket.parent()
            || path.extension().is_none_or(|ext| ext != "grpc")
        {
            return Err(invalid());
        }
        Ok(path)
    }
}
