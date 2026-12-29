#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{platform_show_window, platform_title_change};
#[cfg(target_os = "macos")]
pub use mac::{platform_show_window, platform_title_change};
#[cfg(target_os = "windows")]
pub use windows::{platform_show_window, platform_title_change};

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn platform_show_window(_browser: Option<&mut cef::Browser>) {}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn platform_title_change(_browser: Option<&mut cef::Browser>, _title: Option<&cef::CefString>) {
}
