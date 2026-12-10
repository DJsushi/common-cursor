//! common-cursor desktop UI: a Tauri shell around the Vue frontend in `ui/src`.
//!
//! The Rust side is only a bridge (PLAN.md §16.2): the frontend sends `RequestBody`s to the
//! daemon through one command and receives the daemon's events as Tauri events. All state lives
//! in the daemon, so closing the window hides it and quitting the UI leaves the daemon running.

// Windows release builds must not open a console (harmless elsewhere).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod tray;

use tauri::{Manager, WindowEvent};

fn main() {
    let result = tauri::Builder::default()
        .manage(bridge::Bridge::default())
        .invoke_handler(tauri::generate_handler![bridge::request, bridge::snap])
        .setup(|app| {
            tray::install(app)?;
            tauri::async_runtime::spawn(bridge::pump(app.handle().clone()));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing hides the window; the tray's Quit is the only way out.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("common-cursor-ui: {e}");
        std::process::exit(1);
    }
}

/// Show and focus the main window.
fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}
