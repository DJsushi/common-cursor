//! The tray icon: show window, lock toggle, quit.

use cc_ipc::RequestBody;
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Manager, Wry};

/// The lock item, kept so daemon events can update its check mark.
pub(crate) struct Tray {
    /// "Lock" toggle.
    lock: CheckMenuItem<Wry>,
}

/// Build the tray icon and its menu.
pub(crate) fn install(app: &App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show window", true, None::<&str>)?;
    let lock = CheckMenuItem::with_id(
        app,
        "lock",
        "Lock (kick everyone off)",
        true,
        false,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit UI", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &lock, &quit])?;
    app.manage(Tray { lock: lock.clone() });
    let mut tray = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "show" => crate::show_main(app),
            "lock" => toggle_lock(app, lock.is_checked().unwrap_or(false)),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                crate::show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Reflect the daemon's lock state in the menu.
pub(crate) fn set_locked(tray: &Tray, locked: bool) {
    let _ = tray.lock.set_checked(locked);
}

/// Send `Lock` to the daemon through the bridge's connection.
fn toggle_lock(app: &AppHandle, locked: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let bridge = app.state::<crate::bridge::Bridge>();
        if let Err(e) = crate::bridge::request(bridge, RequestBody::Lock { locked }).await {
            eprintln!("common-cursor-ui: lock: {e}");
        }
    });
}
