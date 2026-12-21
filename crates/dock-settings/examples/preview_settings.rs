//! Standalone preview launcher for the Windows 11 "Ajustes do Dock" window.
//!
//! Useful for inspecting layout, fonts, and themes on Windows 11 without touching the live Dock
//! or hiding the native taskbar.

#[cfg(windows)]
fn main() {
    use crossbeam_channel::unbounded;
    use dock_core::{DockConfig, ThemeMode};
    use dock_settings::window::{SettingsCommand, SettingsHost};
    use dock_settings::{SettingsEvent, SettingsTab};
    use std::io::BufRead;

    let mut cfg = DockConfig::default();
    let mut initial_dark = true;
    let mut initial_tab: Option<SettingsTab> = None;
    let mut read_stdin = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dark" => {
                initial_dark = true;
                cfg.theme = ThemeMode::Dark;
            }
            "--light" => {
                initial_dark = false;
                cfg.theme = ThemeMode::Light;
            }
            "--stdin" => read_stdin = true,
            "--tab" => {
                if let Some(val) = args.next()
                    && let Ok(idx) = val.parse::<usize>()
                    && let Some(&tab) = SettingsTab::ALL.get(idx)
                {
                    initial_tab = Some(tab);
                }
            }
            _ => {}
        }
    }

    let (tx, rx) = unbounded();
    let host = SettingsHost::spawn(cfg.clone(), initial_dark, tx)
        .expect("failed to spawn settings window");

    if let Some(tab) = initial_tab {
        let _ = host.send(SettingsCommand::SelectTab(tab));
    }

    let (cmd_tx, cmd_rx) = unbounded::<String>();
    if read_stdin {
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines().map_while(Result::ok) {
                if cmd_tx.send(line).is_err() {
                    break;
                }
            }
        });
    }

    loop {
        crossbeam_channel::select! {
            recv(rx) -> msg => match msg {
                Ok(SettingsEvent::CloseRequested) | Err(_) => break,
                Ok(SettingsEvent::ConfigChanged(updated)) => {
                    cfg = updated;
                }
                Ok(SettingsEvent::ResetDefaults) => {
                    cfg = DockConfig::default();
                }
                Ok(SettingsEvent::RestoreNativeTaskbarNow) => {}
            },
            recv(cmd_rx) -> line => match line {
                Ok(cmd) => {
                    let parts: Vec<&str> = cmd.split_whitespace().collect();
                    match parts.as_slice() {
                        ["tab", idx_str] => {
                            if let Ok(idx) = idx_str.parse::<usize>()
                                && let Some(&tab) = SettingsTab::ALL.get(idx)
                            {
                                let _ = host.send(SettingsCommand::SelectTab(tab));
                            }
                        }
                        ["dark"] => {
                            cfg.theme = ThemeMode::Dark;
                            let _ = host.send(SettingsCommand::Sync {
                                config: cfg.clone(),
                                system_is_dark: true,
                            });
                        }
                        ["light"] => {
                            cfg.theme = ThemeMode::Light;
                            let _ = host.send(SettingsCommand::Sync {
                                config: cfg.clone(),
                                system_is_dark: false,
                            });
                        }
                        ["quit"] => {
                            let _ = host.send(SettingsCommand::Shutdown);
                            break;
                        }
                        _ => {}
                    }
                }
                Err(_) => {
                    // Stdin closed: keep the window open until the user closes it.
                    while let Ok(ev) = rx.recv() {
                        if matches!(ev, SettingsEvent::CloseRequested) {
                            break;
                        }
                    }
                    break;
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("preview_settings is a Windows-only example (build with x86_64-pc-windows-msvc).");
}
