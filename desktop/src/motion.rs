use gpui::App;

#[cfg(target_os = "linux")]
pub fn follow_desktop(cx: &mut App) {
    use ashpd::desktop::settings::{
        APPEARANCE_NAMESPACE, REDUCED_MOTION_KEY, ReducedMotion, Settings,
    };
    use futures_util::StreamExt;

    const INTERFACE: &str = "org.gnome.desktop.interface";
    const ANIMATIONS: &str = "enable-animations";

    cx.set_reduce_motion(true);
    cx.spawn(async move |cx| {
        let Ok(settings) = Settings::new().await else {
            return;
        };
        let mut changes = settings.receive_setting_changed().await.ok();
        loop {
            let reduced = match settings.reduced_motion().await {
                Ok(value) => matches!(value, ReducedMotion::ReducedMotion),
                Err(_) => !settings
                    .read::<bool>(INTERFACE, ANIMATIONS)
                    .await
                    .unwrap_or(false),
            };
            cx.update(|cx| cx.set_reduce_motion(reduced));
            let Some(changes) = &mut changes else { break };
            if changes
                .filter(|change| {
                    std::future::ready(matches!(
                        (change.namespace(), change.key()),
                        (APPEARANCE_NAMESPACE, REDUCED_MOTION_KEY) | (INTERFACE, ANIMATIONS)
                    ))
                })
                .next()
                .await
                .is_none()
            {
                break;
            }
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
pub fn follow_desktop(cx: &mut App) {
    use objc2_app_kit::NSWorkspace;

    let workspace = NSWorkspace::sharedWorkspace();
    cx.set_reduce_motion(workspace.accessibilityDisplayShouldReduceMotion());
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            cx.update(|cx| {
                cx.set_reduce_motion(workspace.accessibilityDisplayShouldReduceMotion())
            });
        }
    })
    .detach();
}
