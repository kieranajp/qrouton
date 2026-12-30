use qrouton_gpui::window;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use qrouton_gpui::{session, strings};
use session::{Mode, State};
use std::{
    env,
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use tokio::runtime::Builder;

fn readiness(socket: &Path, name: &OsStr) -> io::Result<File> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let suffix = name
        .to_str()
        .and_then(|n| n.strip_prefix("window-"))
        .ok_or_else(invalid)?;
    if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    let file = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(socket.with_file_name(name))?;
    let info = file.metadata()?;
    if !info.is_file()
        || info.uid() != unsafe { libc::getuid() }
        || info.nlink() != 1
        || info.len() != 0
        || info.mode() & 0o077 != 0
    {
        return Err(invalid());
    }
    Ok(file)
}

fn said(arg: &OsStr) -> Option<String> {
    arg.to_str().filter(|n| !n.is_empty()).map(str::to_owned)
}

/// What the launcher is told once the window has settled, if anything.
fn answer(status: &State, remote: bool) -> Option<Vec<u8>> {
    match status {
        State::Connected => Some(vec![1]),
        State::Error(reason) if remote => {
            Some(format!("{}{reason}", strings::LAUNCH_FAILED).into_bytes())
        }
        _ => None,
    }
}

// Catches a remote window that fails without telling the launcher why, or in a way
// that reads as success.
#[test]
fn a_remote_window_gives_the_launcher_its_reason() {
    let refused = State::Error("Not connected to forge.\n\nssh: no".into());
    let told = answer(&refused, true).unwrap();
    assert_eq!(told, b"failed: Not connected to forge.\n\nssh: no");
    assert_eq!(answer(&refused, false), None);
    assert_eq!(answer(&State::Connected, true), Some(vec![1]));
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (path, mode, ready, notice, host) = match args.as_slice() {
        [flag] if flag == "--font-licenses" => {
            println!(
                "{}\n{}\n{}",
                include_str!("../assets/fonts/Inter-OFL.txt"),
                include_str!("../assets/fonts/SpaceGrotesk-OFL.txt"),
                include_str!("../assets/fonts/JetBrainsMono-OFL.txt")
            );
            return ExitCode::SUCCESS;
        }
        [fixture, socket] if fixture == "--fixture" => (socket, Mode::Fixture, None, None, None),
        [socket, name, flag, notice] if flag == "--start" => {
            (socket, Mode::Normal, Some(name), said(notice), None)
        }
        [socket, name, flag, notice, remote, host]
            if flag == "--start" && remote == "--host" && said(host).is_some() =>
        {
            (socket, Mode::Normal, Some(name), said(notice), said(host))
        }
        _ => {
            let _ = writeln!(io::stderr(), "{}", strings::USAGE);
            return ExitCode::FAILURE;
        }
    };
    let socket = PathBuf::from(path);
    if !socket.is_absolute() || socket.extension().is_none_or(|ext| ext != "grpc") {
        let _ = writeln!(io::stderr(), "{}", strings::USAGE);
        return ExitCode::FAILURE;
    }
    let Ok(ready) = ready.map(|name| readiness(&socket, name)).transpose() else {
        let _ = writeln!(io::stderr(), "{}", strings::READY_ERROR);
        return ExitCode::FAILURE;
    };
    let remote = host.is_some();
    let endpoint = if ready.is_some() {
        let endpoint = match host {
            Some(host) => session::Endpoint::remote(&socket, &host, notice),
            None => session::Endpoint::launched(socket, notice),
        };
        let Ok(endpoint) = endpoint else {
            let _ = writeln!(io::stderr(), "{}", strings::BAD_LAUNCHER);
            return ExitCode::FAILURE;
        };
        endpoint
    } else {
        socket.into()
    };
    gpui_platform::application().run(move |cx: &mut App| {
        qrouton_gpui::ui::install_fonts(cx);
        qrouton_gpui::motion::follow_desktop(cx);
        if cfg!(target_os = "macos") {
            qrouton_gpui::platform::install_menus(cx);
        }
        let bounds = Bounds::centered(None, size(px(1440.), px(860.)), cx);
        let (commands, updates, task) = session::channels(endpoint, mode);
        let mut startup = updates.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(strings::TITLE.into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(gpui::point(px(10.), px(18.))),
                }),
                window_decorations: Some(gpui::WindowDecorations::Client),
                ..Default::default()
            },
            move |window, cx| {
                let main = window.window_handle().window_id();
                cx.on_window_closed(move |cx, id| {
                    if id == main {
                        cx.quit();
                    }
                })
                .detach();
                window
                    .observe_button_layout_changed(|window, _| window.refresh())
                    .detach();
                let runtime = Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect(strings::RUNTIME_ERROR);
                let join = runtime.spawn(task);
                let mut worker = Some((runtime, join, commands.clone()));
                cx.on_app_quit(move |_| {
                    if let Some((worker, join, control)) = worker.take() {
                        control.shutdown();
                        worker.block_on(async {
                            let _ = tokio::time::timeout(Duration::from_millis(700), join).await;
                        });
                        worker.shutdown_timeout(Duration::from_millis(100));
                    }
                    async {}
                })
                .detach();
                cx.new(|cx| window::Workbench::new(commands, updates, window, cx))
            },
        );
        cx.spawn(async move |_| {
            if let Err(error) = opened.await {
                let _ = writeln!(io::stderr(), "{}: {error:#}", strings::WINDOW_ERROR);
                std::process::exit(1);
            }
            if let Some(mut file) = ready {
                let initial = startup
                    .wait_for(|v| matches!(v.status, State::Connected | State::Error(_)))
                    .await;
                let status = initial.as_ref().map(|view| &view.status).ok();
                let answer = status.and_then(|status| answer(status, remote));
                // In one write, because the launcher reads as soon as there is any.
                let sent = answer.is_some_and(|answer| file.write_all(&answer).is_ok());
                if !sent || !matches!(status, Some(State::Connected)) {
                    let reason = match status {
                        Some(State::Error(reason)) if remote => reason,
                        _ => strings::READY_ERROR,
                    };
                    let _ = writeln!(io::stderr(), "{reason}");
                    std::process::exit(1);
                }
            }
        })
        .detach();
        cx.activate(true);
    });
    ExitCode::SUCCESS
}

#[test]
fn readiness_only_writes_a_private_precreated_file_beside_the_socket() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("host.grpc");
    let file = tempfile::Builder::new()
        .prefix("window-")
        .rand_bytes(0)
        .suffix("77")
        .tempfile_in(dir.path())
        .unwrap();
    symlink(file.path(), dir.path().join("window-78")).unwrap();
    for invalid in [
        "./window-77",
        "../window-77",
        "window-78",
        "window-79",
        "host.grpc",
    ] {
        assert!(
            readiness(&socket, OsStr::new(invalid)).is_err(),
            "{invalid}"
        );
    }
    assert!(!dir.path().join("window-79").exists());
    let name = file.path().file_name().unwrap();
    readiness(&socket, name).unwrap().write_all(&[1]).unwrap();
    assert_eq!(std::fs::read(file.path()).unwrap(), [1]);
    assert!(readiness(&socket, name).is_err());
}
