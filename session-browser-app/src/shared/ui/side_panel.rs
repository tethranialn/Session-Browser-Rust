//! Side-panel model backed by the engine-independent feature state.
pub use session_browser_core::features::sidebar::{SidebarService, SidebarSite, SidebarState, SIDEBAR_SERVICES};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_panel_catalogue_has_only_https_sites() {
        assert_eq!(SIDEBAR_SERVICES.len(), 4);
        assert!(SIDEBAR_SERVICES.iter().all(|site| site.url.starts_with("https://")));
    }
}
