//! The tray icon and its menu. The icon never shows the core's state (D27); it follows the
//! taskbar's colour, read when the icon is made and each time the menu opens.

use std::sync::Arc;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::launch::Intent;
use crate::shared::Shared;

pub const TRAY_ID: &str = "main";
const TOOLTIP: &str = "Alweice Hub";
const OPEN_ID: &str = "open";
const QUIT_ID: &str = "quit";

const DARK_TASKBAR_ICON: &[u8] = include_bytes!("../icons/tray-dark.png");
const LIGHT_TASKBAR_ICON: &[u8] = include_bytes!("../icons/tray-light.png");

fn icon(light: bool) -> tauri::Result<Image<'static>> {
    Image::from_bytes(if light {
        LIGHT_TASKBAR_ICON
    } else {
        DARK_TASKBAR_ICON
    })
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(app, OPEN_ID, "Open Alweice Hub", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, QUIT_ID, "Quit", true, None::<&str>)?;
    Menu::with_items(app, &[&open, &separator, &quit])
}

fn shared(app: &AppHandle) -> Arc<Shared> {
    app.state::<Arc<Shared>>().inner().clone()
}

/// Re-reads the taskbar colour and changes the icon only when it differs.
fn follow_theme(app: &AppHandle) {
    let shared = shared(app);
    let light = shared.platform.tray_theme.is_light_taskbar();
    if shared.swap_tray_light(light) == Some(light) {
        return;
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        match icon(light) {
            Ok(image) => {
                if let Err(e) = tray.set_icon(Some(image)) {
                    shared.log(&format!("tray error {e}"));
                }
            }
            Err(e) => shared.log(&format!("tray error {e}")),
        }
    }
}

fn build(app: &AppHandle, shared: &Shared) -> tauri::Result<()> {
    let light = shared.platform.tray_theme.is_light_taskbar();
    shared.swap_tray_light(light);
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon(light)?)
        .tooltip(TOOLTIP)
        .menu(&menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            OPEN_ID => crate::window::open(app),
            QUIT_ID => crate::app::quit(app, Intent::Quit),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => crate::window::open(tray.app_handle()),
            TrayIconEvent::Click {
                button: MouseButton::Right,
                button_state: MouseButtonState::Up,
                ..
            } => follow_theme(tray.app_handle()),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

/// Makes the tray icon; a failure is logged and the app runs on without it.
pub fn create(app: &AppHandle, shared: &Shared) {
    match build(app, shared) {
        Ok(()) => shared.log("tray created"),
        Err(e) => shared.log(&format!("tray error {e}")),
    }
}

/// Rebuilds the menu after a state change. Its items do not change yet (S6 adds the update item).
pub fn refresh_menu(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    match menu(app) {
        Ok(m) => {
            if let Err(e) = tray.set_menu(Some(m)) {
                shared(app).log(&format!("tray error {e}"));
            }
        }
        Err(e) => shared(app).log(&format!("tray error {e}")),
    }
}

/// Removes the icon from the taskbar. Tauri keeps the icon in its resource table, so dropping a
/// handle is not enough. Main thread only.
pub fn remove(app: &AppHandle, shared: &Shared) {
    if let Some(tray) = app.remove_tray_by_id(TRAY_ID) {
        drop(tray);
        shared.log("tray removed");
    }
}
