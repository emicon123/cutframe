//! The native macOS app menu (ADR-0010, task 0430). macOS needs a menu bar with the standard Edit
//! items, or ⌘Z / ⌘X / ⌘C / ⌘V / ⌘A never reach the text fields in the WKWebView.
//!
//! It is Tauri's default macOS menu with one change: **Quit** (⌘Q) closes the main window
//! instead of terminating the process, so it goes through the same `CloseRequested` →
//! `QuitRequested` flow as the window's close button (unsaved changes, a running export). The
//! predefined quit item calls `-[NSApp terminate:]`, which Tauri cannot intercept.
//!
//! The editor's own commands stay in the UI (the in-window menu and its shortcuts). The labels are
//! the system-style English ones Tauri's default menu has; the UI may replace this menu later
//! with one built from its action registry (translated labels) through Tauri's menu API.

use tauri::menu::{AboutMetadata, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, Runtime};

use crate::MAIN_WINDOW;

/// Menu id of the Quit item.
const QUIT: &str = "quit";

/// The menu bar: app (About, Services, Hide, Quit), Edit, View, Window.
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let info = app.package_info();
    let name = info.name.clone();
    let about = AboutMetadata {
        name: Some(name.clone()),
        version: Some(info.version.to_string()),
        copyright: app.config().bundle.copyright.clone(),
        ..Default::default()
    };
    let app_menu = Submenu::with_items(
        app,
        &name,
        true,
        &[
            &PredefinedMenuItem::about(app, None, Some(about))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, QUIT, format!("Quit {name}"), true, Some("Cmd+Q"))?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let view = Submenu::with_items(
        app,
        "View",
        true,
        &[&PredefinedMenuItem::fullscreen(app, None)?],
    )?;
    // Tauri registers the submenu with this id as AppKit's Window menu (the window list).
    let window = Submenu::with_id_and_items(
        app,
        tauri::menu::WINDOW_SUBMENU_ID,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;
    Menu::with_items(app, &[&app_menu, &edit, &view, &window])
}

/// Handles the menu's own items (the predefined ones act in AppKit directly).
pub fn on_menu_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    if event.id() != QUIT {
        return;
    }
    // `close` emits `CloseRequested` like the close button; the app exits once the main window
    // is gone.
    match app.get_webview_window(MAIN_WINDOW) {
        Some(window) => {
            if let Err(err) = window.close() {
                tracing::error!(%err, "cannot close the main window to quit");
            }
        }
        None => app.exit(0),
    }
}
