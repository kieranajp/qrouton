use crate::{
    commands::{EditCommand, Shortcut},
    session::Zoom,
    window::Workbench,
};
use gpui::{
    App, Context, Div, KeyBinding, Menu, MenuItem, OsAction, Stateful, SystemMenuType, Window,
    actions, prelude::*,
};

actions!(
    qrouton,
    [
        About,
        Restart,
        Settings,
        Quit,
        CloseWindow,
        NewSession,
        SessionActions,
        NewShell,
        Undo,
        Redo,
        Cut,
        Copy,
        Paste,
        SelectAll,
        Find,
        ZoomIn,
        ZoomOut,
        ActualSize,
        FullScreen,
        Switch,
        Documents,
        Tabs,
        MoveLeft,
        MoveRight,
        Minimize,
        Maximize,
        Hide,
        HideOthers,
        ShowAll,
        Help,
    ]
);

pub(crate) const ACTIONS: &[(Shortcut, &dyn gpui::Action)] = &[
    (Shortcut::About, &About),
    (Shortcut::Restart, &Restart),
    (Shortcut::Settings, &Settings),
    (Shortcut::Quit, &Quit),
    (Shortcut::CloseWindow, &CloseWindow),
    (Shortcut::NewSession, &NewSession),
    (Shortcut::SessionActions, &SessionActions),
    (Shortcut::NewShell, &NewShell),
    (Shortcut::Edit(EditCommand::Undo), &Undo),
    (Shortcut::Edit(EditCommand::Redo), &Redo),
    (Shortcut::Edit(EditCommand::Cut), &Cut),
    (Shortcut::Edit(EditCommand::Copy), &Copy),
    (Shortcut::Edit(EditCommand::Paste), &Paste),
    (Shortcut::Edit(EditCommand::SelectAll), &SelectAll),
    (Shortcut::Find, &Find),
    (Shortcut::Scale(Zoom::In), &ZoomIn),
    (Shortcut::Scale(Zoom::Out), &ZoomOut),
    (Shortcut::Scale(Zoom::Reset), &ActualSize),
    (Shortcut::FullScreen, &FullScreen),
    (Shortcut::Switch, &Switch),
    (Shortcut::Documents, &Documents),
    (Shortcut::TabMenu, &Tabs),
    (Shortcut::MoveTab(-1), &MoveLeft),
    (Shortcut::MoveTab(1), &MoveRight),
    (Shortcut::Minimize, &Minimize),
    (Shortcut::Maximize, &Maximize),
];

pub(crate) struct NativeMenus;
impl gpui::Global for NativeMenus {}

pub fn install_menus(cx: &mut App) {
    cx.set_global(NativeMenus);
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Help, cx| {
        crate::commands::browse("https://github.com/kieranajp/qrouton", cx)
    });
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
    ]);
    let bindings = ACTIONS
        .iter()
        .filter_map(|(command, action)| {
            let key = command.mac_key()?;
            Some(KeyBinding::load(&key, action.boxed_clone(), None, false, None, cx).unwrap())
        })
        .collect::<Vec<_>>();
    cx.bind_keys(bindings);
    cx.set_menus(menus(false));
}

/// Puts the restart in the qrouton menu while one is waiting, and takes it out after.
pub(crate) fn offer_restart(waits: bool, cx: &mut App) {
    if cx.has_global::<NativeMenus>() {
        cx.set_menus(menus(waits));
    }
}

fn menus(restart: bool) -> [Menu; 7] {
    let mut own = vec![MenuItem::action("About qrouton", About)];
    if restart {
        own.push(MenuItem::action(crate::strings::restart::MENU, Restart));
    }
    own.extend([
        MenuItem::separator(),
        MenuItem::action("Settings…", Settings),
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Hide qrouton", Hide),
        MenuItem::action("Hide others", HideOthers),
        MenuItem::action("Show all", ShowAll),
        MenuItem::separator(),
        MenuItem::action("Quit qrouton", Quit),
    ]);
    [
        Menu::new("qrouton").items(own),
        Menu::new("File").items([
            MenuItem::action("New session…", NewSession),
            MenuItem::action(crate::strings::NEW_SHELL, NewShell),
            MenuItem::separator(),
            MenuItem::action("Close window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select all", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find…", Find),
        ]),
        Menu::new("View").items([
            MenuItem::action("Zoom in", ZoomIn),
            MenuItem::action("Zoom out", ZoomOut),
            MenuItem::action("Actual size", ActualSize),
            MenuItem::separator(),
            MenuItem::action("Toggle full screen", FullScreen),
        ]),
        Menu::new("Session").items([
            MenuItem::action("Session actions…", SessionActions),
            MenuItem::action("Switch session…", Switch),
            MenuItem::action("Documents", Documents),
            MenuItem::separator(),
            MenuItem::action("All tabs", Tabs),
            MenuItem::action("Move tab left", MoveLeft),
            MenuItem::action("Move tab right", MoveRight),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Maximize),
        ]),
        Menu::new("Help").items([MenuItem::action("qrouton on GitHub", Help)]),
    ]
}

// Catches a menu that offers a restart with nothing installed, or never offers one.
#[test]
fn the_menu_offers_a_restart_only_while_one_waits() {
    let offered = |waits| {
        let [own, ..] = menus(waits);
        own.items.iter().any(
            |item| matches!(item, MenuItem::Action { action, .. } if action.partial_eq(&Restart)),
        )
    };
    assert!(offered(true) && !offered(false));
}

impl Workbench {
    pub(crate) fn native_actions(
        &self,
        mut root: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        for &(command, action) in ACTIONS {
            if !self.command_allowed(command, cx) {
                continue;
            }
            let Some(intent) = self.resolve(command, cx) else {
                continue;
            };
            let epoch = self.view.epoch;
            let selection = self.view.selection;
            root = root.on_boxed_action(
                action,
                cx.listener(move |this, _: &dyn gpui::Action, window: &mut Window, cx| {
                    if this.view.epoch == epoch
                        && this.view.selection == selection
                        && this.resolve(command, cx).as_ref() == Some(&intent)
                    {
                        this.invoke(command, window, cx);
                    }
                }),
            );
        }
        root
    }
}

/// The primary selection, which holds the last text selected in any program. Only Linux has one.
#[cfg(target_os = "linux")]
pub(crate) fn read_primary(cx: &App) -> Option<String> {
    cx.read_from_primary()?.text()
}
#[cfg(target_os = "linux")]
pub(crate) fn write_primary(text: String, cx: &App) {
    cx.write_to_primary(gpui::ClipboardItem::new_string(text));
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn read_primary(_: &App) -> Option<String> {
    None
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn write_primary(_: String, _: &App) {}
