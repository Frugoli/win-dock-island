use clap::Parser;
use std::path::PathBuf;

/// Win Dock Island: macOS-style GPU-accelerated Dock + Dynamic Island for Windows 11.
/// Both start by default; `--no-dock` / `--no-island` turn one of them off for this session.
#[derive(Debug, Clone, Default, Parser, PartialEq, Eq)]
#[command(name = "Win Dock Island", version, about)]
pub struct Cli {
    /// Custom path to config.toml (defaults to %APPDATA%/dock-win11/config.toml).
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Immediately restore the native Windows 11 taskbar and work area, then exit.
    #[arg(long)]
    pub restore_taskbar: bool,

    /// Keep the native Windows 11 taskbar visible during this session.
    #[arg(long)]
    pub no_hide_taskbar: bool,

    /// Register dock-win11 to start automatically with Windows 11 and exit.
    #[arg(long)]
    pub install_autostart: bool,

    /// Remove dock-win11 from Windows 11 automatic startup and exit.
    #[arg(long)]
    pub uninstall_autostart: bool,

    /// Open the macOS-style Settings panel on startup.
    #[arg(long)]
    pub open_settings: bool,

    /// Do not start the Dock this session (Dynamic Island only).
    #[arg(long)]
    pub no_dock: bool,

    /// Do not show the Dynamic Island this session (Dock only).
    #[arg(long)]
    pub no_island: bool,

    /// Sent by the WSL launcher (scripts/launch-win-island.sh) when Ubuntu opens: the running
    /// instance reconnects the Dynamic Island right away instead of waiting for its next check.
    #[arg(long)]
    pub wsl_ready: bool,
}

impl Cli {
    /// Parses this process's arguments. `--help`/`--version` print and exit as usual; any other
    /// error (an unknown flag) falls back to the defaults instead of refusing to start, since a
    /// GUI-subsystem process has no console to show clap's message.
    pub fn from_env_or_default() -> Self {
        match Self::try_parse() {
            Ok(cli) => cli,
            Err(err) if !err.use_stderr() => err.exit(),
            Err(err) => {
                tracing::warn!("ignoring invalid command line: {err}");
                Self::default()
            }
        }
    }

    /// Parses the arguments a second launch forwarded (`args[0]` is the executable).
    pub fn try_parse_from_args(args: &[String]) -> Self {
        Self::try_parse_from(args).unwrap_or_default()
    }

    pub fn resolve_config_path(&self) -> PathBuf {
        if let Some(ref custom) = self.config {
            return custom.clone();
        }
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("dock-win11")
            .join("config.toml")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_flags_and_resolves_config_path() {
        let parsed = Cli::parse_from([
            "dock-win11",
            "--no-hide-taskbar",
            "--open-settings",
            "--config",
            "/tmp/custom-dock.toml",
        ]);
        assert!(parsed.no_hide_taskbar);
        assert!(parsed.open_settings);
        assert!(!parsed.restore_taskbar);
        assert!(!parsed.no_dock && !parsed.no_island && !parsed.wsl_ready);

        let flags = Cli::parse_from(["app", "--no-dock", "--no-island", "--wsl-ready"]);
        assert!(flags.no_dock && flags.no_island && flags.wsl_ready);
        assert_eq!(Cli::default(), Cli::parse_from(["app"]));

        let forwarded: Vec<String> = ["C:\\App.exe", "--wsl-ready"].map(String::from).to_vec();
        assert!(Cli::try_parse_from_args(&forwarded).wsl_ready);
        let unknown: Vec<String> = ["C:\\App.exe", "--bogus"].map(String::from).to_vec();
        assert_eq!(Cli::try_parse_from_args(&unknown), Cli::default());
        assert_eq!(parsed.resolve_config_path(), PathBuf::from("/tmp/custom-dock.toml"));

        let default_cli = Cli::parse_from(["dock-win11"]);
        assert!(default_cli
            .resolve_config_path()
            .to_string_lossy()
            .ends_with("dock-win11/config.toml"));
    }
}
