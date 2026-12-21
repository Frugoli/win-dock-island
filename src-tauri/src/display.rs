//! Monitors, DPI conversion and window placement.
//!
//! With the Dock running, the top island on the primary monitor is placed in the Dock's top
//! bar (from the monitor's top edge, not the work area's): `window_gap` below the top edge and
//! `window_gap` above the maximized windows, centered on the monitor like the notch in the macOS
//! menu bar. The Dock keeps that strip reserved and every window `window_gap` away from the
//! edges; the island's own panels ignore that gap (`without_window_gap`).
//!
//! `Monitor::work_area()` is physical. Bounds are computed in logical pixels with the *target*
//! monitor's scale factor and converted back with that same factor, then applied as physical
//! values (a `LogicalPosition` would be converted with the window's *current* monitor factor,
//! which is wrong across monitors with different DPI).

use crate::AppState;
use island_core::settings::DisplayMode;
use island_core::window_bounds::{
    compute_window_bounds, top_bar_island_bounds, without_window_gap, Rect,
};
use serde::Serialize;
use std::time::Duration;
use tauri::{AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, Runtime};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PhysRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    index: usize,
    id: usize,
    label: String,
    width: u32,
    height: u32,
    is_primary: bool,
}

fn monitors<R: Runtime>(app: &AppHandle<R>) -> (Vec<Monitor>, Option<Monitor>) {
    (app.available_monitors().unwrap_or_default(), app.primary_monitor().ok().flatten())
}

fn same_monitor(a: &Monitor, b: &Monitor) -> bool {
    a.position() == b.position() && a.size() == b.size()
}

fn selected_monitor<R: Runtime>(app: &AppHandle<R>, index: i64) -> Option<Monitor> {
    let (list, primary) = monitors(app);
    if list.is_empty() {
        return primary;
    }
    let idx = index.clamp(0, list.len() as i64 - 1) as usize;
    list.into_iter().nth(idx)
}

fn is_primary<R: Runtime>(app: &AppHandle<R>, mon: &Monitor) -> bool {
    match app.primary_monitor().ok().flatten() {
        Some(primary) => same_monitor(&primary, mon),
        None => mon.position().x == 0 && mon.position().y == 0,
    }
}

/// The island's monitor is the primary one (the only monitor the Dock lives on).
pub fn selected_is_primary<R: Runtime>(app: &AppHandle<R>) -> bool {
    let index = app.state::<AppState>().settings().display_index;
    selected_monitor(app, index).is_some_and(|m| is_primary(app, &m))
}

pub fn position_window<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else { return };
    let state = app.state::<AppState>();
    let settings = state.settings();
    let Some(mon) = selected_monitor(app, settings.display_index) else { return };

    let sf = mon.scale_factor();
    let wa = mon.work_area();
    let wa_logical = Rect {
        x: wa.position.x as f64 / sf,
        y: wa.position.y as f64 / sf,
        width: wa.size.width as f64 / sf,
        height: wa.size.height as f64 / sf,
    };
    // The Dock reserves the primary monitor's work area (its edge, the top bar and the window gap).
    let dock_here = state.dock.is_running() && is_primary(app, &mon);
    let b = if dock_here {
        let mon_logical = Rect {
            x: mon.position().x as f64 / sf,
            y: mon.position().y as f64 / sf,
            width: mon.size().width as f64 / sf,
            height: mon.size().height as f64 / sf,
        };
        let gap = dock_app::embedded::window_gap() as f64;
        let dock_area = without_window_gap(&mon_logical, &wa_logical, gap);
        match settings.display_mode {
            DisplayMode::TopIsland => top_bar_island_bounds(&mon_logical, &dock_area, gap),
            DisplayMode::SidePanel => compute_window_bounds(
                settings.display_mode,
                settings.side_anchor,
                &dock_area,
                settings.top_offset_px,
            ),
        }
    } else {
        compute_window_bounds(settings.display_mode, settings.side_anchor, &wa_logical, settings.top_offset_px)
    };
    let size = PhysicalSize::new((b.width * sf).round() as u32, (b.height * sf).round() as u32);
    let pos = PhysicalPosition::new((b.x * sf).round() as i32, (b.y * sf).round() as i32);
    let _ = win.set_size(size);
    let _ = win.set_position(pos);

    *state.selected_monitor.lock().unwrap_or_else(|e| e.into_inner()) = Some(PhysRect {
        x: mon.position().x,
        y: mon.position().y,
        width: mon.size().width as i32,
        height: mon.size().height as i32,
    });
}

pub fn list_displays<R: Runtime>(app: &AppHandle<R>) -> Vec<DisplayInfo> {
    let (list, primary) = monitors(app);
    list.iter()
        .enumerate()
        .map(|(index, m)| {
            let sf = m.scale_factor();
            let label = match m.name() {
                Some(n) if !n.trim().is_empty() && !n.starts_with(r"\\.\") => n.clone(),
                _ => format!("Monitor {}", index + 1),
            };
            DisplayInfo {
                index,
                id: index,
                label,
                width: (m.size().width as f64 / sf).round() as u32,
                height: (m.size().height as f64 / sf).round() as u32,
                is_primary: primary.as_ref().map(|p| same_monitor(p, m)).unwrap_or(index == 0),
            }
        })
        .collect()
}

fn monitors_signature<R: Runtime>(app: &AppHandle<R>) -> String {
    let (list, _) = monitors(app);
    list.iter()
        .map(|m| {
            let wa = m.work_area();
            format!(
                "{:?}|{:?}|{:?}|{:?}|{:?}|{}",
                m.name(),
                m.position(),
                m.size(),
                wa.position,
                wa.size,
                m.scale_factor()
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Replaces Electron's display-added/removed/metrics-changed (including the taskbar
/// changing size): every 3s compare the monitors' geometry and reposition when it changes.
pub fn start_monitor_watch<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        let mut last = monitors_signature(&app);
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let sig = monitors_signature(&app);
            if sig != last {
                last = sig;
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || position_window(&handle));
            }
        }
    });
}
