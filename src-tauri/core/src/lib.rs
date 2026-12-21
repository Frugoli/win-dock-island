//! Platform logic of the Dynamic Island (Win Dock Island) that does not depend on Tauri, so it can be
//! unit-tested on Linux (`cargo test -p island-core`) without WebKitGTK.

pub mod bridge;
pub mod settings;
pub mod window_bounds;
pub mod wsl;

#[cfg(windows)]
pub mod job;
