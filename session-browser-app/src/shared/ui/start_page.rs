//! Start-page model built from the same AI service catalogue as the core.
pub use session_browser_core::features::ai::{AiProvider, AiService, AI_SERVICES};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StartPageModel {
    pub product_title: &'static str,
    pub search_placeholder: &'static str,
    pub services: Vec<StartPageService>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StartPageService {
    pub provider: AiProvider,
    pub title: &'static str,
    pub url: &'static str,
}

impl Default for StartPageModel {
    fn default() -> Self {
        Self {
            product_title: crate::shared::ui::branding::PRODUCT_TITLE,
            search_placeholder: "Поиск в интернете…",
            services: AI_SERVICES.iter().map(|service| StartPageService {
                provider: service.provider,
                title: service.display_name,
                url: service.url,
            }).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_page_uses_branded_identity_and_https_ai_services() {
        let page = StartPageModel::default();
        assert_eq!(page.product_title, "{session::browser} [R]");
        assert_eq!(page.services.len(), 4);
        assert!(page.services.iter().all(|service| service.url.starts_with("https://")));
    }
}
