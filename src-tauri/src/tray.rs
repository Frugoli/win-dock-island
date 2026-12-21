//! System tray, same labels and actions as the former Electron tray, plus the Dock items.
//! Items are updated through their handles instead of rebuilding the menu.
//!
//! The native taskbar is hidden while the Dock runs: this icon is reached through the Dock's
//! status icons (the tray chevron), like any other notification-area icon.

use crate::AppState;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

pub struct TrayHandles {
    toggle: MenuItem<Wry>,
    fullscreen: CheckMenuItem<Wry>,
    dock: CheckMenuItem<Wry>,
    dock_settings: MenuItem<Wry>,
}

const TRAY_PNG: &[u8] = include_bytes!("../../build/tray-icon.png");

fn toggle_label(state: &AppState) -> &'static str {
    if !state.island_enabled() {
        "Dynamic Island desligada (--no-island)"
    } else if state.is_waiting_for_wsl() {
        "Dynamic Island: aguardando o WSL"
    } else if state.is_hidden_by_user() {
        "Mostrar Dynamic Island"
    } else {
        "Ocultar Dynamic Island"
    }
}

fn dock_label(state: &AppState) -> &'static str {
    if state.cli.no_dock {
        "Dock (desligada nesta sessão: --no-dock)"
    } else {
        "Dock"
    }
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let island_on = state.island_enabled() && !state.is_waiting_for_wsl();
    let toggle = MenuItem::with_id(app, "toggle", toggle_label(&state), island_on, None::<&str>)?;
    let refresh = MenuItem::with_id(app, "refresh", "Atualizar limites agora", true, None::<&str>)?;
    let fullscreen = CheckMenuItem::with_id(
        app,
        "fullscreen",
        "Ocultar automaticamente em tela cheia",
        true,
        settings.auto_hide_fullscreen,
        None::<&str>,
    )?;
    let dock = CheckMenuItem::with_id(
        app,
        "dock",
        dock_label(&state),
        !state.cli.no_dock,
        settings.dock_enabled && !state.cli.no_dock,
        None::<&str>,
    )?;
    let dock_settings =
        MenuItem::with_id(app, "dock-settings", "Ajustes do Dock…", state.dock.is_running(), None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &toggle,
            &refresh,
            &PredefinedMenuItem::separator(app)?,
            &dock,
            &dock_settings,
            &PredefinedMenuItem::separator(app)?,
            &fullscreen,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(TRAY_PNG)?)
        .tooltip("Win Dock Island — Dock + Dynamic Island (limites dos agentes de IA)")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .build(app)?;

    *state.tray.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(TrayHandles { toggle, fullscreen, dock, dock_settings });
    Ok(())
}

/// Brings the tray items in line with the current state.
pub fn sync(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let guard = state.tray.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = guard.as_ref() {
        let _ = t.toggle.set_text(toggle_label(&state));
        let _ = t.toggle.set_enabled(state.island_enabled() && !state.is_waiting_for_wsl());
        let _ = t.fullscreen.set_checked(settings.auto_hide_fullscreen);
        let _ = t.dock.set_checked(settings.dock_enabled && !state.cli.no_dock);
        let _ = t.dock_settings.set_enabled(state.dock.is_running());
    }
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        "toggle" => crate::toggle_hidden_by_user(app),
        "refresh" => app.state::<AppState>().bridge.refresh_now(),
        "fullscreen" => {
            let s = app.state::<AppState>().settings();
            crate::apply_settings(app, &serde_json::json!({ "autoHideFullscreen": !s.auto_hide_fullscreen }), true);
        }
        "dock" => {
            let s = app.state::<AppState>().settings();
            crate::apply_settings(app, &serde_json::json!({ "dockEnabled": !s.dock_enabled }), true);
        }
        "dock-settings" => {
            crate::dock::open_settings(app);
        }
        "quit" => app.exit(0),
        _ => {}
    }
    sync(app);
}
