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
            cx.update(|cx| cx.set_reduce_motion(reduced(None, None)));
            return;
        };
        let mut changes = settings.receive_setting_changed().await.ok();
        loop {
            let portal = settings.reduced_motion().await.ok();
            let animations = settings.read(INTERFACE, ANIMATIONS).await.ok();
            let reduced = reduced(
                portal.map(|value| matches!(value, ReducedMotion::ReducedMotion)),
                animations,
            );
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

/// The portal's answer wins over GNOME's animation switch. Motion plays unless one asks for less.
#[cfg(target_os = "linux")]
fn reduced(portal: Option<bool>, animations: Option<bool>) -> bool {
    portal.unwrap_or(animations == Some(false))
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

// Catches a return to holding still when neither the portal nor GNOME answers.
#[cfg(all(test, target_os = "linux"))]
#[test]
fn motion_plays_when_the_desktop_states_no_preference() {
    assert!(!reduced(None, None));
    assert!(reduced(None, Some(false)));
    assert!(!reduced(None, Some(true)));
    assert!(reduced(Some(true), Some(true)));
    assert!(!reduced(Some(false), Some(false)));
}
