use crate::{
    machine::{Here, Machine},
    session::Rpc,
    window::Workbench,
};
use gpui::{Context, Window};
use qrouton_rpc::v1::{
    self, capability_request::Call, capability_service_client::CapabilityServiceClient,
    event::Payload,
};
use std::sync::{Arc, LazyLock, Mutex};
use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf, process::Stdio};
use tokio::process::Command;
use tonic::Status;

static CLIPBOARD: LazyLock<Option<Mutex<arboard::Clipboard>>> =
    LazyLock::new(|| arboard::Clipboard::new().ok().map(Mutex::new));
pub(crate) fn clipboard_available() -> bool {
    CLIPBOARD.is_some()
}
fn pasteboard(
    write: impl FnOnce(&mut arboard::Clipboard) -> Result<(), arboard::Error>,
) -> Result<(), Status> {
    let failed = || Status::unavailable("Clipboard unavailable.");
    let mut clipboard = CLIPBOARD
        .as_ref()
        .ok_or_else(failed)?
        .lock()
        .map_err(|_| failed())?;
    write(&mut clipboard).map_err(|_| failed())
}
fn picture(image: &gpui::RenderImage) -> arboard::ImageData<'static> {
    let size = image.size(0);
    let mut bytes = image.as_bytes(0).unwrap().to_vec();
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2)
    }
    arboard::ImageData {
        width: size.width.into(),
        height: size.height.into(),
        bytes: bytes.into(),
    }
}
pub(crate) fn copy_image(image: Arc<gpui::RenderImage>) -> Result<(), Status> {
    pasteboard(|c| c.set_image(picture(&image)))
}
pub(crate) fn copy_path(path: PathBuf) -> Result<(), Status> {
    pasteboard(|c| c.set_text(path.to_string_lossy()))
}
pub(crate) async fn open_video(_: Here, path: PathBuf) -> Result<(), Status> {
    let mut cmd = Command::new(if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    });
    let status = cmd
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    if status.is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err(Status::unavailable("No video player available."))
    }
}
pub(crate) fn can_open(_: Here) -> bool {
    static OPEN: LazyLock<bool> =
        LazyLock::new(|| supported(&Machine::default()).contains(&"reveal"));
    *OPEN
}

/// What this window offers a daemon. One elsewhere has no use for this
/// computer's files, and no right to ask for them. Its updates are not this computer's.
pub(crate) fn supported(machine: &Machine) -> Vec<&'static str> {
    let mut groups = vec!["window"];
    #[cfg(target_os = "linux")]
    let available = |name: &str| {
        use std::os::unix::fs::PermissionsExt;
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|dir| {
            dir.join(name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    };
    #[cfg(target_os = "linux")]
    let (open, chime) = (available("xdg-open"), available("canberra-gtk-play"));
    #[cfg(target_os = "macos")]
    let (open, chime) = (
        std::path::Path::new("/usr/bin/open").exists(),
        std::path::Path::new("/usr/bin/afplay").exists(),
    );
    if machine.here().is_some() {
        groups.extend(["chooseDirectory", "updates"]);
        if open {
            groups.extend(["reveal", "openText"])
        }
        if clipboard_available() {
            groups.push("copyFile")
        }
    }
    if chime {
        groups.push("chime")
    }
    groups
}

fn needs_you(chrome: &v1::ChromeFields, root: &[u8]) -> bool {
    let slug = root.rsplit(|c| *c == b'/').next().unwrap_or_default();
    chrome.sessions.iter().any(|session| {
        session.slug.as_bytes() == slug
            && session
                .summary
                .as_ref()
                .is_some_and(|s| s.running && s.state == "needs_you")
    })
}

fn local(_: Here, path: Vec<u8>, reveal: bool) -> Option<Command> {
    let path = PathBuf::from(OsString::from_vec(path));
    if !path.is_absolute() {
        return None;
    }
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("/usr/bin/open");
    #[cfg(target_os = "macos")]
    if reveal {
        cmd.arg("-R");
    } else {
        cmd.arg("-t");
    }
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("xdg-open");
    #[cfg(target_os = "linux")]
    let path = if reveal && !path.is_dir() {
        path.parent()?.to_owned()
    } else {
        path
    };
    cmd.arg(path);
    Some(cmd)
}

enum FileAction {
    Copy(PathBuf),
    Run(Command),
}

/// What a daemon's request does to a file, if its files are here to be used.
fn on_files(here: Option<Here>, call: Call) -> Option<FileAction> {
    let here = here?;
    match call {
        Call::CopyFile(c) => {
            let path = PathBuf::from(OsString::from_vec(c.path));
            path.is_absolute().then_some(FileAction::Copy(path))
        }
        Call::Reveal(c) => local(here, c.path, true).map(FileAction::Run),
        Call::OpenText(c) => local(here, c.path, false).map(FileAction::Run),
        _ => None,
    }
}

impl Rpc {
    fn answer(&self, mut reply: v1::CapabilityServiceAnswerRequest, operation: Option<Call>) {
        let rpc = self.clone();
        self.runtime.spawn(async move {
            if !rpc.active() {
                return;
            }
            let mut requested = operation.is_some();
            let operation = match operation {
                Some(call @ (Call::CopyFile(_) | Call::Reveal(_) | Call::OpenText(_))) => {
                    match on_files(rpc.machine.here(), call) {
                        Some(FileAction::Copy(target)) => {
                            requested = false;
                            if !target.is_file()
                                || pasteboard(|cb| cb.set().file_list(&[target])).is_err()
                            {
                                reply.error = Some("Couldn’t copy this file.".into());
                            }
                            None
                        }
                        Some(FileAction::Run(cmd)) => Some(cmd),
                        None => None,
                    }
                }
                Some(Call::Chime(c)) => {
                    let snapshot =
                        v1::event_service_client::EventServiceClient::new(rpc.channel.clone())
                            .snapshot(
                                rpc.identity
                                    .request(v1::EventServiceSnapshotRequest { session: None }),
                            )
                            .await;
                    if !rpc.active() {
                        return;
                    }
                    if !snapshot
                        .ok()
                        .and_then(|r| r.into_inner().chrome)
                        .is_some_and(|chrome| needs_you(&chrome, &c.session_root))
                    {
                        requested = false;
                        None
                    } else {
                        #[cfg(target_os = "linux")]
                        let mut cmd = Command::new("canberra-gtk-play");
                        #[cfg(target_os = "linux")]
                        cmd.args(["-i", "message-new-instant"]);
                        #[cfg(target_os = "macos")]
                        let mut cmd = Command::new("/usr/bin/afplay");
                        #[cfg(target_os = "macos")]
                        cmd.arg("/System/Library/Sounds/Glass.aiff");
                        Some(cmd)
                    }
                }
                _ => None,
            };
            if let Some(mut cmd) = operation {
                match cmd
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await
                {
                    Ok(status) if status.success() => (),
                    Ok(status) => reply.error = Some(status.to_string()),
                    Err(err) => reply.error = Some(err.to_string()),
                }
            } else if reply.unavailable || requested {
                reply.unavailable = true;
                reply.error = Some("This desktop cannot perform that action.".into());
            }
            if reply.id != 0 && rpc.active() {
                let _ = CapabilityServiceClient::new(rpc.channel)
                    .answer(rpc.identity.request(reply))
                    .await;
            }
        });
    }
}

impl Workbench {
    pub(crate) fn desktop_event(
        &mut self,
        payload: Payload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rpc) = self.view.rpc.clone().filter(Rpc::active) else {
            return;
        };
        match payload {
            Payload::CapabilityRequest(req) => {
                let mut reply = v1::CapabilityServiceAnswerRequest {
                    id: req.id,
                    ..Default::default()
                };
                let mut operation = None;
                match req.call {
                    Some(Call::Focused(_)) => reply.focused = window.is_window_active(),
                    Some(Call::Raise(_)) => {
                        cx.activate(true);
                        window.activate_window();
                    }
                    Some(Call::Notice(msg)) => self.warning = Some(msg.text),
                    Some(Call::SessionShown(_)) => (),
                    Some(c @ (Call::Reveal(_) | Call::OpenText(_))) => operation = Some(c),
                    Some(Call::CopyFile(c)) if self.gallery.read(cx).copying_file(&c.path) => {
                        operation = Some(Call::CopyFile(c))
                    }
                    Some(Call::Chime(chime)) => {
                        if !window.is_window_active()
                            || chime.session_root != self.view.chrome.root.as_bytes()
                        {
                            operation = Some(Call::Chime(chime))
                        }
                    }
                    _ => reply.unavailable = true,
                }
                if operation.is_some() || req.id != 0 {
                    rpc.answer(reply, operation);
                }
            }
            Payload::Ollama(status) => {
                if let Some(window) = self.settings {
                    let _ = window.update(cx, |settings, _, cx| {
                        settings.download_event(&rpc, status, cx)
                    });
                }
            }
            Payload::AssemblyRequested(offer) => {
                if !self.assembly.claimed(&offer.ticket, cx) {
                    self.ticket = Some(offer.ticket);
                    self.offer_ticket(cx);
                }
            }
            _ => self.assembly_event(&payload, cx),
        }
        cx.notify();
    }

    pub(crate) fn offer_ticket(&mut self, cx: &mut Context<Self>) {
        if !self.form_open()
            && self.confirm.is_none()
            && self.switching.is_none()
            && !self.view.chrome.welcoming
            && !self.view.chrome.placing
            && let Some(ticket) = self.ticket.take()
        {
            self.dismiss(cx);
            self.new_session(ticket, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_live_needs_you_in_the_named_session_can_chime() {
        let mut chrome = v1::ChromeFields {
            sessions: vec![v1::SessionRow {
                slug: "bill".into(),
                summary: Some(v1::AgentSummary {
                    state: "needs_you".into(),
                    running: true,
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(needs_you(&chrome, b"/tmp/bill"));
        assert!(!needs_you(&chrome, b"/tmp/other"));
        chrome.sessions[0].summary.as_mut().unwrap().running = false;
        assert!(!needs_you(&chrome, b"/tmp/bill"));
        chrome.sessions[0].summary.as_mut().unwrap().running = true;
        chrome.sessions[0].summary.as_mut().unwrap().state = "idle".into();
        assert!(!needs_you(&chrome, b"/tmp/bill"));
    }
    // Catches a remote daemon opening or copying a file of this computer's that has
    // the same name as its own.
    #[test]
    fn a_daemon_elsewhere_cannot_act_on_a_file_that_is_also_here() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().as_os_str().as_encoded_bytes().to_vec();
        for call in [
            Call::Reveal(v1::RevealCall { path: path.clone() }),
            Call::OpenText(v1::OpenTextCall { path: path.clone() }),
            Call::CopyFile(v1::CopyFileCall { path }),
        ] {
            assert!(on_files(Machine::default().here(), call.clone()).is_some());
            assert!(on_files(Machine::away("forge").here(), call).is_none());
        }
    }
    // Catches a remote daemon being told that it may use this computer's files.
    #[test]
    fn a_remote_window_offers_only_itself_and_its_sound() {
        let away = supported(&Machine::away("forge"));
        assert!(away.contains(&"window"));
        assert!(away.iter().all(|name| ["window", "chime"].contains(name)));
        let here = supported(&Machine::default());
        assert!(here.contains(&"chooseDirectory") && here.contains(&"updates"));
        assert_eq!(here.contains(&"chime"), away.contains(&"chime"));
    }
    #[test]
    fn local_open_keeps_non_utf8_as_one_argument_and_rejects_relative_paths() {
        let here = Machine::default().here().unwrap();
        let path = b"/tmp/one \xff --test".to_vec();
        let command = local(here, path.clone(), false).unwrap();
        assert_eq!(
            command.as_std().get_args().last(),
            Some(OsString::from_vec(path).as_os_str())
        );
        assert!(local(here, b"-test".to_vec(), false).is_none());
    }
}

#[test]
fn gallery_clipboard_uses_rgba_pixels_instead_of_a_filename_or_bgra() {
    let frame = image::Frame::new(image::RgbaImage::from_pixel(
        3,
        2,
        image::Rgba([1, 2, 3, 200]),
    ));
    let clip = picture(&gpui::RenderImage::new([frame]));
    assert_eq!((clip.width, clip.height), (3, 2));
    assert_eq!(clip.bytes.as_ref(), [3, 2, 1, 200].repeat(6));
}
