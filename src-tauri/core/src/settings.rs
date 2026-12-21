//! `IslandSettings`, same fields and defaults as the renderer
//! (`src/hooks/useIslandTelemetry.ts`, `src/types/telemetry.ts`).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisplayMode {
    TopIsland,
    SidePanel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SideAnchor {
    BottomRight,
    MiddleRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OpenAnimation {
    Genie,
    Spring,
    /// No motion: the island jumps between states (opt-in replacement for the OS reduced-motion flag).
    Instant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IslandSettings {
    pub wsl_distro: String,
    pub display_index: i64,
    pub auto_hide_fullscreen: bool,
    pub expand_on_hover: bool,
    pub poll_interval_sec: f64,
    pub top_offset_px: f64,
    pub display_mode: DisplayMode,
    pub side_anchor: SideAnchor,
    pub open_animation: OpenAnimation,
    /// The macOS-style Dock runs together with the island by default (Win Dock Island).
    pub dock_enabled: bool,
}

impl Default for IslandSettings {
    fn default() -> Self {
        Self {
            wsl_distro: String::new(),
            display_index: 0,
            auto_hide_fullscreen: true,
            expand_on_hover: true,
            poll_interval_sec: 180.0,
            top_offset_px: 8.0,
            display_mode: DisplayMode::TopIsland,
            side_anchor: SideAnchor::BottomRight,
            open_animation: OpenAnimation::Genie,
            dock_enabled: true,
        }
    }
}

impl IslandSettings {
    /// Applies the keys of `partial` (a JSON object) one by one, like `{ ...settings, ...partial }`.
    /// A key whose value has the wrong type is skipped instead of discarding the whole update.
    pub fn merged(&self, partial: &Value) -> IslandSettings {
        let mut current = serde_json::to_value(self).unwrap_or(Value::Null);
        if let (Value::Object(cur), Value::Object(p)) = (&mut current, partial) {
            for (key, value) in p {
                let previous = cur.insert(key.clone(), value.clone());
                if serde_json::from_value::<IslandSettings>(Value::Object(cur.clone())).is_err() {
                    match previous {
                        Some(prev) => cur.insert(key.clone(), prev),
                        None => cur.remove(key),
                    };
                }
            }
        }
        serde_json::from_value(current).unwrap_or_else(|_| self.clone())
    }

    pub fn load(path: &Path) -> IslandSettings {
        match fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
                Ok(v) => IslandSettings::default().merged(&v),
                Err(_) => IslandSettings::default(),
            },
            Err(_) => IslandSettings::default(),
        }
    }

    /// Writes to `<file>.tmp` and renames it over the target.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }

    pub fn poll_interval_secs(&self) -> u64 {
        if self.poll_interval_sec.is_finite() && self.poll_interval_sec > 0.0 {
            self.poll_interval_sec.round() as u64
        } else {
            180
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn serializes_with_the_renderer_field_names() {
        let v = serde_json::to_value(IslandSettings::default()).unwrap();
        assert_eq!(
            v,
            json!({
                "wslDistro": "", "displayIndex": 0, "autoHideFullscreen": true, "expandOnHover": true,
                "pollIntervalSec": 180.0, "topOffsetPx": 8.0,
                "displayMode": "top-island", "sideAnchor": "bottom-right", "openAnimation": "genie",
                "dockEnabled": true
            })
        );
    }

    #[test]
    fn merge_applies_valid_keys_and_skips_invalid_ones() {
        let s = IslandSettings::default().merged(&json!({
            "displayMode": "side-panel", "sideAnchor": "nope", "pollIntervalSec": 300, "unknown": 1
        }));
        assert_eq!(s.display_mode, DisplayMode::SidePanel);
        assert_eq!(s.side_anchor, SideAnchor::BottomRight);
        assert_eq!(s.poll_interval_secs(), 300);
    }

    #[test]
    fn dock_is_on_by_default_and_old_files_without_the_key_keep_it_on() {
        assert!(IslandSettings::default().dock_enabled);
        // island-settings.json written by Win Dynamic Island (no dockEnabled key).
        let old = IslandSettings::default().merged(&json!({ "displayMode": "side-panel" }));
        assert!(old.dock_enabled);
        let off = old.merged(&json!({ "dockEnabled": false }));
        assert!(!off.dock_enabled);
        assert!(!off.merged(&json!({ "dockEnabled": "yes" })).dock_enabled);
    }

    #[test]
    fn open_animation_accepts_instant_and_rejects_unknown() {
        let s = IslandSettings::default().merged(&json!({ "openAnimation": "instant" }));
        assert_eq!(s.open_animation, OpenAnimation::Instant);
        let s = s.merged(&json!({ "openAnimation": "wobble" }));
        assert_eq!(s.open_animation, OpenAnimation::Instant);
    }

    #[test]
    fn load_and_save_roundtrip_and_tolerate_garbage() {
        let dir = std::env::temp_dir().join(format!("island-settings-test-{}", std::process::id()));
        let file = dir.join("island-settings.json");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(IslandSettings::load(&file), IslandSettings::default());

        let mut s = IslandSettings::default();
        s.wsl_distro = "Ubuntu".into();
        s.save(&file).unwrap();
        assert_eq!(IslandSettings::load(&file), s);

        fs::write(&file, "{ not json").unwrap();
        assert_eq!(IslandSettings::load(&file), IslandSettings::default());
        let _ = fs::remove_dir_all(&dir);
    }
}
