//! Optional features and platform adapters.
#[cfg(target_os = "windows")]
pub mod updates;
pub mod ai;
pub mod extensions;
pub mod player;
pub mod sidebar;
