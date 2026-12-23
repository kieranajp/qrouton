mod grid;
mod window;

use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, actions, px, size,
};
use qrouton_gpui::{session, strings};
use std::{env, path::PathBuf, process::ExitCode, time::Duration};
use tokio::runtime::Builder;

actions!(trial, [Quit, CloseWindow]);

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(socket) = args.next().map(PathBuf::from).filter(|path| {
        path.is_absolute()
            && path.extension().is_some_and(|ext| ext == "grpc")
            && args.next().is_none()
    }) else {
        eprintln!("{}", strings::USAGE);
        return ExitCode::FAILURE;
    };
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.on_action(|_: &Quit, cx| cx.quit());
        #[cfg(target_os = "macos")]
        {
            cx.on_action(|_: &CloseWindow, cx| cx.quit());
            cx.bind_keys([
                gpui::KeyBinding::new("cmd-q", Quit, None),
                gpui::KeyBinding::new("cmd-w", CloseWindow, None),
            ]);
        }
        let bounds = Bounds::centered(None, size(px(1120.), px(680.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(strings::TITLE.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let (commands, updates, task) = session::channels(socket);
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
                eprintln!("{}: {error:#}", strings::WINDOW_ERROR);
                std::process::exit(1);
            }
        })
        .detach();
        cx.activate(true);
    });
    ExitCode::SUCCESS
}
