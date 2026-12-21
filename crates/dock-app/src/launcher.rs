//! Process-level helpers used by the app host (formerly the `dock-win11` binary's `main.rs`):
//! logging, the maintenance commands that run and exit, and the Dock config loading rules.

use crate::cli::Cli;
use dock_core::DockConfig;
use dock_win32::{create_platform_bridge, install_panic_guard, restore_taskbar_emergency};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

/// Logs go to `dock.log` next to the Dock's `config.toml` (`%APPDATA%\dock-win11\dock.log`).
pub fn init_logging(config_path: &Path) -> PathBuf {
    let log_path = config_path
        .parent()
        .map(|p| p.join("dock.log"))
        .unwrap_or_else(|| PathBuf::from("dock.log"));
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));

    if let Ok(file) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
    }
    log_path
}

pub fn current_exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "Win Dock Island.exe".to_string())
}

/// `--restore-taskbar`, `--install-autostart` and `--uninstall-autostart` run and exit, even
/// while another instance is running (they must never be swallowed by the single-instance
/// check). Returns `None` for a normal launch.
pub fn run_maintenance(cli: &Cli, exe_path: &str) -> Option<Result<(), String>> {
    if cli.restore_taskbar {
        install_panic_guard();
        restore_taskbar_emergency();
        return Some(Ok(()));
    }
    if !(cli.install_autostart || cli.uninstall_autostart) {
        return None;
    }
    install_panic_guard();
    let os = create_platform_bridge();
    let enable = cli.install_autostart;
    Some(os.set_autostart(enable, exe_path).map_err(|e| {
        let verb = if enable { "install" } else { "remove" };
        format!("failed to {verb} autostart: {e}")
    }))
}

/// Loads the Dock config: a corrupted `config.toml` is backed up and replaced by defaults
/// instead of refusing to start; `--no-hide-taskbar` keeps the native taskbar this session.
pub fn load_dock_config(config_path: &Path, no_hide_taskbar: bool) -> DockConfig {
    let (mut config, recovery_warning) = DockConfig::load_or_recover(config_path);
    if let Some(warning) = recovery_warning {
        tracing::warn!("{warning}");
    }
    if no_hide_taskbar {
        config.hide_native_taskbar = false;
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn maintenance_commands_execute_cleanly_in_headless_mode() {
        let dir = std::env::temp_dir().join(format!("dock_launcher_cli_{}", std::process::id()));
        let cfg = dir.join("config.toml");

        let log_path = init_logging(&cfg);
        assert!(log_path.to_string_lossy().ends_with("dock.log"));
        let exe = current_exe_path();
        let run = |args: &[&str]| run_maintenance(&Cli::parse_from(args), &exe);
        assert_eq!(run(&["app", "--restore-taskbar"]), Some(Ok(())));
        assert_eq!(run(&["app", "--install-autostart"]), Some(Ok(())));
        assert_eq!(run(&["app", "--uninstall-autostart"]), Some(Ok(())));
        assert_eq!(run(&["app"]), None);
        assert_eq!(run(&["app", "--open-settings", "--no-dock"]), None);

        let config = load_dock_config(&cfg, true);
        assert!(!config.hide_native_taskbar);
        let _ = std::fs::remove_dir_all(dir);
    }
}
