//! Shared URL and imported-credential validation.
use crate::accounts::Account;
use url::Url;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UrlPolicyError {
    InvalidUrl,
    UnsupportedScheme,
    CredentialsNotAllowed,
    MissingHost,
}

pub fn parse_web_url(value: &str) -> Result<Url, UrlPolicyError> {
    let url = Url::parse(value).map_err(|_| UrlPolicyError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(UrlPolicyError::UnsupportedScheme);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UrlPolicyError::CredentialsNotAllowed);
    }
    if url.host_str().is_none() {
        return Err(UrlPolicyError::MissingHost);
    }
    Ok(url)
}

pub fn imported_account(account: &Account, include_encrypted_password: bool) -> Account {
    account.export_copy(include_encrypted_password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_credential_free_http_and_https_urls_are_accepted() {
        assert_eq!(
            parse_web_url("https://example.com").unwrap().host_str(),
            Some("example.com")
        );
        assert_eq!(
            parse_web_url("file:///etc/passwd"),
            Err(UrlPolicyError::UnsupportedScheme)
        );
        assert_eq!(
            parse_web_url("https://user:pass@example.com"),
            Err(UrlPolicyError::CredentialsNotAllowed)
        );
        assert_eq!(parse_web_url("not a url"), Err(UrlPolicyError::InvalidUrl));
    }
}
