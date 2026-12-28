//! Engine-independent navigation policy for Session Browser.
//!
//! The CEF adapter must parse the URL first and pass its canonical scheme and
//! hostname here. This module deliberately does not implement a URL parser.

use super::GroupKind;

/// Navigation restrictions derived from one Session Browser group.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupNavigationPolicy {
    pub kind: GroupKind,
    /// Canonical hostname of an isolated group's site (for example,
    /// `example.com`). Normal-browser groups do not use this field.
    pub domain: String,
}

/// Relevant fields obtained from the browser engine's URL parser.
///
/// `hostname` must be the parser's canonical ASCII hostname (IDNA converted
/// to ASCII when applicable). `is_about_blank` must only be true for the
/// exact `about:blank` URL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsedNavigationTarget<'a> {
    pub scheme: &'a str,
    pub hostname: &'a str,
    pub has_username: bool,
    pub has_password: bool,
    pub is_about_blank: bool,
}

/// A navigation target that violates the application's URL policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationError {
    UnsupportedScheme,
    CredentialsNotAllowed,
    MissingHostname,
    InvalidGroupDomain,
    OutsideGroupDomain,
}

impl std::fmt::Display for NavigationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::UnsupportedScheme => "only HTTP and HTTPS navigation is allowed",
            Self::CredentialsNotAllowed => "credentials in URLs are not allowed",
            Self::MissingHostname => "navigation target has no hostname",
            Self::InvalidGroupDomain => "isolated group has an invalid domain",
            Self::OutsideGroupDomain => "navigation target is outside the isolated group's domain",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for NavigationError {}

/// Validate a URL after it has been parsed by the browser engine.
///
/// Normal-browser groups may navigate to any HTTP(S) hostname. An isolated
/// group may navigate only to its configured domain or a true subdomain of
/// that domain. Exact `about:blank` is permitted only in normal-browser groups,
/// matching the existing Electron behavior.
pub fn validate_navigation(
    group: &GroupNavigationPolicy,
    target: &ParsedNavigationTarget<'_>,
) -> Result<(), NavigationError> {
    if target.is_about_blank
        && target.scheme.eq_ignore_ascii_case("about")
        && target.hostname.is_empty()
        && group.kind == GroupKind::NormalBrowser
        && !target.has_username
        && !target.has_password
    {
        return Ok(());
    }

    if !(target.scheme.eq_ignore_ascii_case("http") || target.scheme.eq_ignore_ascii_case("https"))
    {
        return Err(NavigationError::UnsupportedScheme);
    }

    if target.has_username || target.has_password {
        return Err(NavigationError::CredentialsNotAllowed);
    }

    let hostname = canonical_hostname(target.hostname).ok_or(NavigationError::MissingHostname)?;

    if group.kind == GroupKind::Isolated {
        let domain =
            canonical_hostname(&group.domain).ok_or(NavigationError::InvalidGroupDomain)?;
        if !is_same_domain_or_subdomain(&hostname, &domain) {
            return Err(NavigationError::OutsideGroupDomain);
        }
    }

    Ok(())
}

fn canonical_hostname(hostname: &str) -> Option<String> {
    if hostname.is_empty()
        || !hostname.is_ascii()
        || hostname
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return None;
    }

    // DNS names may be written with one final root dot. Normalize it away.
    let without_root_dot = hostname.strip_suffix('.').unwrap_or(hostname);
    if without_root_dot.is_empty() || without_root_dot.ends_with('.') {
        return None;
    }

    Some(without_root_dot.to_ascii_lowercase())
}

fn is_same_domain_or_subdomain(hostname: &str, domain: &str) -> bool {
    if hostname == domain {
        return true;
    }

    let suffix = format!(".{domain}");
    hostname
        .strip_suffix(&suffix)
        .is_some_and(|prefix| !prefix.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn isolated(domain: &str) -> GroupNavigationPolicy {
        GroupNavigationPolicy {
            kind: GroupKind::Isolated,
            domain: domain.to_owned(),
        }
    }

    fn normal() -> GroupNavigationPolicy {
        GroupNavigationPolicy {
            kind: GroupKind::NormalBrowser,
            domain: String::new(),
        }
    }

    fn target<'a>(scheme: &'a str, hostname: &'a str) -> ParsedNavigationTarget<'a> {
        ParsedNavigationTarget {
            scheme,
            hostname,
            has_username: false,
            has_password: false,
            is_about_blank: false,
        }
    }

    #[test]
    fn isolated_group_allows_its_domain_and_subdomains() {
        let policy = isolated("example.com");

        assert_eq!(
            validate_navigation(&policy, &target("https", "example.com")),
            Ok(())
        );
        assert_eq!(
            validate_navigation(&policy, &target("http", "login.example.com")),
            Ok(())
        );
        assert_eq!(
            validate_navigation(&policy, &target("https", "deep.login.example.com")),
            Ok(())
        );
    }

    #[test]
    fn isolated_group_rejects_lookalike_and_unrelated_domains() {
        let policy = isolated("example.com");

        assert_eq!(
            validate_navigation(&policy, &target("https", "notexample.com")),
            Err(NavigationError::OutsideGroupDomain)
        );
        assert_eq!(
            validate_navigation(&policy, &target("https", "example.com.attacker.test")),
            Err(NavigationError::OutsideGroupDomain)
        );
        assert_eq!(
            validate_navigation(&policy, &target("https", "attacker.test")),
            Err(NavigationError::OutsideGroupDomain)
        );
    }

    #[test]
    fn hostname_comparison_is_case_insensitive_and_accepts_a_root_dot() {
        let policy = isolated("Example.COM.");

        assert_eq!(
            validate_navigation(&policy, &target("HTTPS", "LOGIN.EXAMPLE.COM.")),
            Ok(())
        );
    }

    #[test]
    fn normal_browser_allows_external_http_and_https_hosts() {
        let policy = normal();

        assert_eq!(
            validate_navigation(&policy, &target("https", "unrelated.test")),
            Ok(())
        );
        assert_eq!(
            validate_navigation(&policy, &target("http", "localhost")),
            Ok(())
        );
    }

    #[test]
    fn about_blank_is_allowed_only_for_normal_browser_groups() {
        let mut blank = target("about", "");
        blank.is_about_blank = true;

        assert_eq!(validate_navigation(&normal(), &blank), Ok(()));
        assert_eq!(
            validate_navigation(&isolated("example.com"), &blank),
            Err(NavigationError::UnsupportedScheme)
        );
    }

    #[test]
    fn unsupported_schemes_and_url_credentials_are_rejected() {
        let policy = normal();

        assert_eq!(
            validate_navigation(&policy, &target("file", "example.com")),
            Err(NavigationError::UnsupportedScheme)
        );
        assert_eq!(
            validate_navigation(&policy, &target("javascript", "")),
            Err(NavigationError::UnsupportedScheme)
        );

        let mut username = target("https", "example.com");
        username.has_username = true;
        assert_eq!(
            validate_navigation(&policy, &username),
            Err(NavigationError::CredentialsNotAllowed)
        );

        let mut password = target("https", "example.com");
        password.has_password = true;
        assert_eq!(
            validate_navigation(&policy, &password),
            Err(NavigationError::CredentialsNotAllowed)
        );
    }

    #[test]
    fn missing_hostnames_and_invalid_group_domains_are_rejected() {
        assert_eq!(
            validate_navigation(&normal(), &target("https", "")),
            Err(NavigationError::MissingHostname)
        );
        assert_eq!(
            validate_navigation(&isolated(""), &target("https", "example.com")),
            Err(NavigationError::InvalidGroupDomain)
        );
        assert_eq!(
            validate_navigation(&isolated("example.com"), &target("https", "bad host")),
            Err(NavigationError::MissingHostname)
        );
    }

    #[test]
    fn about_blank_with_credentials_is_not_accepted() {
        let mut blank = target("about", "");
        blank.is_about_blank = true;
        blank.has_username = true;

        assert_eq!(
            validate_navigation(&normal(), &blank),
            Err(NavigationError::UnsupportedScheme)
        );
    }
}
