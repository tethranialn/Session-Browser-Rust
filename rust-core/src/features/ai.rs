//! Configurable AI service catalogue for the browser start page and sidebar.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    ChatGpt,
    Claude,
    Gemini,
    Perplexity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AiService {
    pub provider: AiProvider,
    pub display_name: &'static str,
    pub url: &'static str,
    pub enabled_by_default: bool,
}

pub const AI_SERVICES: [AiService; 4] = [
    AiService {
        provider: AiProvider::ChatGpt,
        display_name: "ChatGPT",
        url: "https://chatgpt.com/",
        enabled_by_default: true,
    },
    AiService {
        provider: AiProvider::Claude,
        display_name: "Claude",
        url: "https://claude.ai/",
        enabled_by_default: true,
    },
    AiService {
        provider: AiProvider::Gemini,
        display_name: "Gemini",
        url: "https://gemini.google.com/",
        enabled_by_default: true,
    },
    AiService {
        provider: AiProvider::Perplexity,
        display_name: "Perplexity",
        url: "https://www.perplexity.ai/",
        enabled_by_default: true,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogue_contains_only_secure_web_entry_points() {
        assert_eq!(AI_SERVICES.len(), 4);
        assert!(AI_SERVICES
            .iter()
            .all(|service| service.url.starts_with("https://")));
        assert!(AI_SERVICES.iter().all(|service| service.enabled_by_default));
    }
}
