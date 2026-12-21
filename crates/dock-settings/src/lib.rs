pub mod model;
pub mod theme;
pub mod widgets;

#[cfg(windows)]
pub mod window;

pub use model::{SettingsEvent, SettingsPanel, SettingsTab};
pub use theme::{Win11Palette, apply_win11_theme, install_win11_fonts};
