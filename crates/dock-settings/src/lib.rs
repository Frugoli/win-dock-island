pub mod model;

#[cfg(windows)]
pub mod window;

pub use model::{SettingsEvent, SettingsPanel, SettingsTab};
