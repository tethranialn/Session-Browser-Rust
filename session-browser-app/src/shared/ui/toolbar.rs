//! Address bar input normalization and safe search fallback.
use session_browser_core::core::{security::{parse_web_url, UrlPolicyError}, settings::SearchProvider};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressAction {
    Navigate(String),
    Search(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressInputError {
    Empty,
    UnsupportedScheme,
    CredentialsNotAllowed,
    InvalidUrl,
}

impl From<UrlPolicyError> for AddressInputError {
    fn from(error: UrlPolicyError) -> Self {
        match error {
            UrlPolicyError::UnsupportedScheme => Self::UnsupportedScheme,
            UrlPolicyError::CredentialsNotAllowed => Self::CredentialsNotAllowed,
            UrlPolicyError::InvalidUrl | UrlPolicyError::MissingHost => Self::InvalidUrl,
        }
    }
}

/// Treat explicit web URLs and host-like inputs as navigation. Other text is
/// searched. Dangerous schemes are rejected rather than silently searched.
pub fn resolve_address_input(value: &str) -> Result<AddressAction, AddressInputError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(AddressInputError::Empty);
    }

    if value.contains("://") {
        let url = parse_web_url(value)?;
        return Ok(AddressAction::Navigate(url.to_string()));
    }

    let looks_like_host = !value.chars().any(char::is_whitespace)
        && (value.contains('.') || value.starts_with("localhost") || value.starts_with('['));
    if looks_like_host {
        let candidate = format!("https://{value}");
        if let Ok(url) = parse_web_url(&candidate) {
            return Ok(AddressAction::Navigate(url.to_string()));
        }
    }

    Ok(AddressAction::Search(value.to_owned()))
}

pub fn search_url(query: &str) -> String {
    search_url_with_provider(SearchProvider::Google, query)
}

pub fn search_url_with_provider(provider: SearchProvider, query: &str) -> String {
    let encoded = query
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect::<String>();
    match provider {
        SearchProvider::Google => format!("https://www.google.com/search?q={encoded}"),
        SearchProvider::Bing => format!("https://www.bing.com/search?q={encoded}"),
        SearchProvider::DuckDuckGo => format!("https://duckduckgo.com/?q={encoded}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_bar_distinguishes_web_urls_hosts_and_search_terms() {
        assert_eq!(
            resolve_address_input(" https://example.com/path ").unwrap(),
            AddressAction::Navigate("https://example.com/path".into())
        );
        assert_eq!(
            resolve_address_input("example.org").unwrap(),
            AddressAction::Navigate("https://example.org/".into())
        );
        assert_eq!(
            resolve_address_input("rust browser profiles").unwrap(),
            AddressAction::Search("rust browser profiles".into())
        );
    }

    #[test]
    fn dangerous_schemes_and_url_credentials_are_not_opened() {
        assert_eq!(
            resolve_address_input("file:///etc/passwd"),
            Err(AddressInputError::UnsupportedScheme)
        );
        assert_eq!(
            resolve_address_input("https://user:pass@example.com"),
            Err(AddressInputError::CredentialsNotAllowed)
        );
    }

    #[test]
    fn search_url_uses_the_selected_provider_without_changing_query_encoding() {
        let query = "rust browser";

        assert_eq!(
            search_url_with_provider(SearchProvider::Google, query),
            "https://www.google.com/search?q=rust+browser"
        );
        assert_eq!(
            search_url_with_provider(SearchProvider::Bing, query),
            "https://www.bing.com/search?q=rust+browser"
        );
        assert_eq!(
            search_url_with_provider(SearchProvider::DuckDuckGo, query),
            "https://duckduckgo.com/?q=rust+browser"
        );
    }

    #[test]
    fn search_url_encodes_query_without_interpreting_markup() {
        assert_eq!(
            search_url("<script>alert(1)</script>"),
            "https://www.google.com/search?q=%3Cscript%3Ealert%281%29%3C%2Fscript%3E"
        );
    }
}
