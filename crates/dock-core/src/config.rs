use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse config TOML: {0}")]
    Deserialize(#[from] toml::de::Error),
    #[error("failed to serialize config TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    #[default]
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VisualPreset {
    #[default]
    SonomaGlass,
    LiquidGlass,
    Win11Mica,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StackDisplayStyle {
    #[default]
    Auto,
    Fan,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StackSortBy {
    #[default]
    DateModified,
    Name,
    DateAdded,
    Kind,
}

/// What a left click does on an app that has more than one open window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MultiWindowClick {
    /// Focus the most recently used window; clicking again while the app is focused cycles windows.
    #[default]
    LastActive,
    /// Open the window thumbnail picker (Windows 11 default behaviour).
    ShowPreviews,
    /// Bring every window of the app to the front (macOS behaviour).
    AllWindows,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedAppConfig {
    pub id: String,
    pub name: String,
    pub exec_path: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub icon_override: Option<String>,
    #[serde(default)]
    pub app_user_model_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackFolderConfig {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub display_style: StackDisplayStyle,
    #[serde(default)]
    pub sort_by: StackSortBy,
    #[serde(default = "default_stack_max_items")]
    pub max_items: usize,
}

fn default_stack_max_items() -> usize {
    24
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockConfig {
    /// Base icon size in logical pixels (macOS range: 32..=96).
    pub icon_size: f32,
    /// Enable macOS parabolic magnification (lupa).
    pub magnification_enabled: bool,
    /// Maximum magnification multiplier when hovering directly over an icon (1.0..=2.2).
    pub magnification_scale: f32,
    /// Influence radius of magnification in icon-slot units (1.5..=5.0).
    pub magnification_radius_slots: f32,
    /// Dock screen edge position.
    pub position: DockPosition,
    /// Automatically hide and show the Dock.
    pub auto_hide: bool,
    /// Delay in milliseconds before revealing auto-hidden Dock at screen edge.
    pub auto_hide_delay_ms: u32,
    /// Bounce app icon when launching an application.
    pub animate_opening: bool,
    /// Show open application indicator dot below/beside running apps.
    pub show_indicators: bool,
    /// Show recent/unpinned apps section separated by a vertical divider.
    pub show_recents: bool,
    /// Maximum number of recent (non-running, non-pinned) apps to keep (macOS default: 3).
    pub max_recent_apps: usize,
    /// Show live window preview thumbnails when hovering running apps.
    pub show_window_previews: bool,
    /// Color theme preference (Auto syncs with Windows 11 Light/Dark mode).
    pub theme: ThemeMode,
    /// Glass visual preset.
    pub visual_preset: VisualPreset,
    /// Glass background tint opacity (0.15..=0.95).
    pub glass_opacity: f32,
    /// Corner radius of the dock pill in logical pixels (8.0..=32.0).
    pub corner_radius: f32,
    /// Margin from the screen edge in logical pixels (0.0..=24.0).
    pub edge_margin: f32,
    /// macOS-style spacing in logical pixels (0.0..=24.0): maximized windows stay this far from
    /// the screen edges, the Dock and the top bar, and the top bar items (Dynamic Island and
    /// status icons) sit this far from the top edge. See [`crate::layout::top_bar_height`].
    pub window_gap: f32,
    /// macOS-style rounded corners on every app window. Windows 11 never rounds maximized
    /// windows, so maximizing one "zooms" it instead (a normal window filling the work area,
    /// like the green button on macOS); maximizing it again puts it back to its previous size.
    pub round_window_corners: bool,
    /// Hide the native Windows 11 taskbar while dock-win11 is running.
    pub hide_native_taskbar: bool,
    /// Reserve desktop WorkArea so maximized windows do not overlap fixed Dock.
    pub reserve_work_area: bool,
    /// Register dock-win11 to start automatically with Windows 11.
    pub start_with_windows: bool,
    /// Show the top-right status icons (Tray, Network, Volume, Battery, Clock), each one on its
    /// own, like the macOS menu bar. The key keeps its old "status pill" name for compatibility.
    pub show_status_pill: bool,
    /// Use 24-hour clock format on the status clock.
    pub clock_24h: bool,
    /// Show functional Windows Recycle Bin at the end of the Dock.
    pub show_trash: bool,
    /// Show the Windows 11 Start button at the beginning of the Dock.
    pub show_start_button: bool,
    /// Show the Windows 11 Task View button (Win+Tab, virtual desktops).
    pub show_task_view_button: bool,
    /// Show the Windows 11 Search button (Win+S).
    pub show_search_button: bool,
    /// Show the Windows 11 Widgets button (Win+W).
    pub show_widgets_button: bool,
    /// Left-click behaviour for apps with several open windows.
    pub multi_window_click: MultiWindowClick,
    /// Maximum number of recent/frequent items listed in each Jump List category (0 hides them).
    pub jump_list_max_items: usize,
    /// Bounce the app icon when a window requests attention (taskbar flash).
    pub bounce_on_attention: bool,
    /// Pinned applications on the left/top section of the Dock.
    pub pinned_apps: Vec<PinnedAppConfig>,
    /// Folder stacks placed right before the Trash icon.
    pub stacks: Vec<StackFolderConfig>,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            icon_size: 52.0,
            magnification_enabled: true,
            magnification_scale: 1.55,
            magnification_radius_slots: 2.6,
            position: DockPosition::Bottom,
            auto_hide: false,
            auto_hide_delay_ms: 120,
            animate_opening: true,
            show_indicators: true,
            show_recents: true,
            max_recent_apps: 3,
            show_window_previews: true,
            theme: ThemeMode::Auto,
            visual_preset: VisualPreset::SonomaGlass,
            glass_opacity: 0.42,
            corner_radius: 20.0,
            edge_margin: 8.0,
            window_gap: crate::layout::DEFAULT_WINDOW_GAP,
            round_window_corners: true,
            hide_native_taskbar: true,
            reserve_work_area: true,
            start_with_windows: true,
            show_status_pill: true,
            clock_24h: true,
            show_trash: true,
            show_start_button: true,
            show_task_view_button: true,
            show_search_button: false,
            show_widgets_button: false,
            multi_window_click: MultiWindowClick::LastActive,
            jump_list_max_items: 10,
            bounce_on_attention: true,
            pinned_apps: default_windows_pinned_apps(),
            stacks: default_windows_stacks(),
        }
    }
}

pub fn default_windows_pinned_apps() -> Vec<PinnedAppConfig> {
    vec![
        PinnedAppConfig {
            id: "explorer".to_string(),
            name: "Explorador de Arquivos".to_string(),
            exec_path: r"C:\Windows\explorer.exe".to_string(),
            args: Vec::new(),
            icon_override: None,
            app_user_model_id: Some("Microsoft.Windows.Explorer".to_string()),
        },
        PinnedAppConfig {
            id: "edge".to_string(),
            name: "Microsoft Edge".to_string(),
            exec_path: r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".to_string(),
            args: Vec::new(),
            icon_override: None,
            app_user_model_id: Some("MSEdge".to_string()),
        },
        PinnedAppConfig {
            id: "terminal".to_string(),
            name: "Terminal".to_string(),
            exec_path: "wt.exe".to_string(),
            args: Vec::new(),
            icon_override: None,
            app_user_model_id: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string()),
        },
        PinnedAppConfig {
            id: "notepad".to_string(),
            name: "Bloco de Notas".to_string(),
            exec_path: r"C:\Windows\System32\notepad.exe".to_string(),
            args: Vec::new(),
            icon_override: None,
            app_user_model_id: None,
        },
    ]
}

pub fn default_windows_stacks() -> Vec<StackFolderConfig> {
    vec![StackFolderConfig {
        id: "downloads".to_string(),
        name: "Downloads".to_string(),
        path: "%USERPROFILE%\\Downloads".to_string(),
        display_style: StackDisplayStyle::Auto,
        sort_by: StackSortBy::DateModified,
        max_items: 24,
    }]
}

/// Largest accepted [`DockConfig::window_gap`] (logical pixels).
pub const MAX_WINDOW_GAP: f32 = 24.0;

impl DockConfig {
    /// Clamps numeric fields to safe operating ranges.
    pub fn sanitized(mut self) -> Self {
        self.icon_size = self.icon_size.clamp(32.0, 96.0);
        self.magnification_scale = self.magnification_scale.clamp(1.0, 2.2);
        self.magnification_radius_slots = self.magnification_radius_slots.clamp(1.2, 5.0);
        self.auto_hide_delay_ms = self.auto_hide_delay_ms.min(2000);
        self.max_recent_apps = self.max_recent_apps.min(10);
        self.glass_opacity = self.glass_opacity.clamp(0.15, 0.95);
        self.corner_radius = self.corner_radius.clamp(6.0, 36.0);
        self.edge_margin = self.edge_margin.clamp(0.0, 32.0);
        self.window_gap = if self.window_gap.is_finite() {
            self.window_gap.clamp(0.0, MAX_WINDOW_GAP)
        } else {
            crate::layout::DEFAULT_WINDOW_GAP
        };
        self.jump_list_max_items = self.jump_list_max_items.min(20);
        for stack in &mut self.stacks {
            stack.max_items = stack.max_items.clamp(1, 64);
        }
        self
    }

    pub fn to_toml(&self) -> Result<String, ConfigError> {
        Ok(toml::to_string_pretty(self)?)
    }

    pub fn from_toml(raw: &str) -> Result<Self, ConfigError> {
        let parsed: Self = toml::from_str(raw)?;
        Ok(parsed.sanitized())
    }

    pub fn load_or_default(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path)?;
        Self::from_toml(&content)
    }

    /// Loads the config, never failing on a corrupted file: an unparsable `config.toml` is
    /// renamed to `config.toml.bad-<unix-secs>` and the defaults are used instead.
    /// Returns the config plus a human-readable warning when a recovery happened.
    pub fn load_or_recover(path: &Path) -> (Self, Option<String>) {
        match Self::load_or_default(path) {
            Ok(cfg) => (cfg, None),
            Err(err) => {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let backup = path.with_extension(format!("toml.bad-{stamp}"));
                let moved = fs::rename(path, &backup).is_ok();
                let warning = if moved {
                    format!(
                        "config inválido ({err}); backup salvo em {} e padrões aplicados",
                        backup.display()
                    )
                } else {
                    format!("config inválido ({err}); padrões aplicados")
                };
                (Self::default(), Some(warning))
            }
        }
    }

    /// Atomically writes the config (`.tmp` + rename) so a crash mid-write never corrupts it.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let serialized = self.to_toml()?;
        let tmp = path.with_extension("toml.tmp");
        {
            use std::io::Write;
            let mut file = fs::File::create(&tmp)?;
            file.write_all(serialized.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Resolves effective dark mode given the OS dark mode state.
    pub fn is_dark(&self, system_is_dark: bool) -> bool {
        match self.theme {
            ThemeMode::Auto => system_is_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }

    /// Returns effective magnification multiplier respecting `magnification_enabled`.
    pub fn effective_magnification_scale(&self) -> f32 {
        if self.magnification_enabled {
            self.magnification_scale
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_sane_and_roundtrips_toml() {
        let cfg = DockConfig::default();
        assert_eq!(cfg.position, DockPosition::Bottom);
        assert_eq!(cfg.visual_preset, VisualPreset::SonomaGlass);
        assert!(cfg.hide_native_taskbar);
        assert!(cfg.show_status_pill);
        assert!(!cfg.pinned_apps.is_empty());
        assert_eq!(cfg.stacks.len(), 1);

        let toml_str = cfg.to_toml().expect("serialize");
        let parsed = DockConfig::from_toml(&toml_str).expect("deserialize");
        assert_eq!(cfg, parsed);
    }

    #[test]
    fn sanitized_clamps_out_of_range_values() {
        let mut cfg = DockConfig {
            icon_size: 5.0,
            magnification_scale: 9.0,
            magnification_radius_slots: 0.1,
            auto_hide_delay_ms: 99999,
            max_recent_apps: 50,
            glass_opacity: -1.0,
            corner_radius: 100.0,
            edge_margin: -5.0,
            window_gap: 99.0,
            ..DockConfig::default()
        };
        cfg.stacks[0].max_items = 0;

        let clean = cfg.sanitized();
        assert_eq!(clean.icon_size, 32.0);
        assert_eq!(clean.magnification_scale, 2.2);
        assert_eq!(clean.magnification_radius_slots, 1.2);
        assert_eq!(clean.auto_hide_delay_ms, 2000);
        assert_eq!(clean.max_recent_apps, 10);
        assert_eq!(clean.glass_opacity, 0.15);
        assert_eq!(clean.corner_radius, 36.0);
        assert_eq!(clean.edge_margin, 0.0);
        assert_eq!(clean.window_gap, MAX_WINDOW_GAP);
        assert_eq!(clean.stacks[0].max_items, 1);
        let nan_gap = DockConfig { window_gap: f32::NAN, ..DockConfig::default() }.sanitized();
        assert_eq!(nan_gap.window_gap, crate::layout::DEFAULT_WINDOW_GAP);
    }

    #[test]
    fn partial_toml_uses_defaults_for_omitted_fields() {
        let partial = r#"
            icon_size = 64.0
            position = "left"
            visual_preset = "liquid_glass"
        "#;
        let parsed = DockConfig::from_toml(partial).expect("parse partial");
        assert_eq!(parsed.icon_size, 64.0);
        assert_eq!(parsed.position, DockPosition::Left);
        assert_eq!(parsed.visual_preset, VisualPreset::LiquidGlass);
        assert!(parsed.magnification_enabled);
        // Configs written before `window_gap` existed get the macOS spacing by default.
        assert_eq!(parsed.window_gap, crate::layout::DEFAULT_WINDOW_GAP);
    }

    #[test]
    fn configs_from_older_versions_with_removed_keys_still_load() {
        // Minimize effects were removed (Windows 11 animates windows itself).
        let old = r#"
            minimize_effect = "genie"
            minimize_into_app_icon = true
            icon_size = 56.0
        "#;
        let parsed = DockConfig::from_toml(old).expect("old keys are ignored");
        assert_eq!(parsed.icon_size, 56.0);
    }

    #[test]
    fn invalid_toml_returns_deserialize_error() {
        let err = DockConfig::from_toml("icon_size = [not a float").unwrap_err();
        assert!(matches!(err, ConfigError::Deserialize(_)));
    }

    #[test]
    fn load_and_save_roundtrip_on_disk() {
        let dir = std::env::temp_dir().join(format!("dock_win11_cfg_{}", uuid::Uuid::new_v4()));
        let file = dir.join("nested").join("config.toml");

        let default_loaded = DockConfig::load_or_default(&file).expect("default when missing");
        assert_eq!(default_loaded, DockConfig::default());

        let mut custom = DockConfig::default();
        custom.icon_size = 72.0;
        custom.theme = ThemeMode::Dark;
        custom.save(&file).expect("save config");

        let reloaded = DockConfig::load_or_default(&file).expect("reload config");
        assert_eq!(reloaded.icon_size, 72.0);
        assert_eq!(reloaded.theme, ThemeMode::Dark);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_config_is_backed_up_and_defaults_are_used() {
        let dir = std::env::temp_dir().join(format!("dock_win11_bad_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        fs::write(&file, "icon_size = [truncated").unwrap();

        let (cfg, warning) = DockConfig::load_or_recover(&file);
        assert_eq!(cfg, DockConfig::default());
        assert!(warning.is_some());
        assert!(!file.exists(), "bad file must be moved aside");
        let backups = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("bad-"))
            .count();
        assert_eq!(backups, 1);

        // Unknown enum value inside an otherwise valid file is also recovered.
        fs::write(&file, "position = \"top\"").unwrap();
        let (cfg2, warning2) = DockConfig::load_or_recover(&file);
        assert_eq!(cfg2.position, DockPosition::Bottom);
        assert!(warning2.is_some());

        // Old configs without the new Win11 fields get sane defaults.
        let (cfg3, w3) = (DockConfig::from_toml("icon_size = 60.0").unwrap(), None::<String>);
        assert!(w3.is_none());
        assert!(cfg3.show_start_button && cfg3.show_task_view_button);
        assert!(!cfg3.show_search_button && !cfg3.show_widgets_button);
        assert_eq!(cfg3.multi_window_click, MultiWindowClick::LastActive);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn theme_and_effective_magnification_helpers() {
        let mut cfg = DockConfig::default();
        cfg.theme = ThemeMode::Auto;
        assert!(cfg.is_dark(true));
        assert!(!cfg.is_dark(false));

        cfg.theme = ThemeMode::Light;
        assert!(!cfg.is_dark(true));

        cfg.theme = ThemeMode::Dark;
        assert!(cfg.is_dark(false));

        cfg.magnification_enabled = false;
        assert_eq!(cfg.effective_magnification_scale(), 1.0);
        cfg.magnification_enabled = true;
        assert_eq!(cfg.effective_magnification_scale(), cfg.magnification_scale);
    }
}
