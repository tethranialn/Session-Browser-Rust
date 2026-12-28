//! Validated cookie transfer records, partition-scoped to prevent account mixing.
use serde::{Deserialize, Serialize};
use url::Url;

pub const COOKIE_BUNDLE_VERSION: u32 = 1;
pub const MAX_COOKIES_PER_BUNDLE: usize = 20_000;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CookieRecord {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    #[serde(default)]
    pub expires_unix: Option<i64>,
    #[serde(default)]
    pub same_site: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CookieBundle {
    pub schema_version: u32,
    pub partition_name: String,
    pub cookies: Vec<CookieRecord>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CookieError {
    UnsupportedVersion,
    InvalidPartition,
    TooManyCookies,
    InvalidCookie,
}

impl CookieBundle {
    pub fn validate(&self) -> Result<(), CookieError> {
        if self.schema_version != COOKIE_BUNDLE_VERSION {
            return Err(CookieError::UnsupportedVersion);
        }
        if !valid_partition(&self.partition_name) {
            return Err(CookieError::InvalidPartition);
        }
        if self.cookies.len() > MAX_COOKIES_PER_BUNDLE {
            return Err(CookieError::TooManyCookies);
        }
        for cookie in &self.cookies {
            if !valid_cookie(cookie) {
                return Err(CookieError::InvalidCookie);
            }
        }
        Ok(())
    }
}

fn valid_partition(value: &str) -> bool {
    ["psb_group_", "psb_tab_"].iter().any(|prefix| {
        value.strip_prefix(prefix).is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
    })
}

fn valid_cookie(cookie: &CookieRecord) -> bool {
    if cookie.name.is_empty()
        || cookie.name.len() > 256
        || cookie.value.len() > 16 * 1024
        || cookie.path.is_empty()
        || !cookie.path.starts_with('/')
        || cookie.path.contains('\0')
        || cookie.domain.is_empty()
        || cookie.domain.len() > 253
        || cookie.same_site.as_deref().is_some_and(|value| {
            !matches!(value, "unspecified" | "no_restriction" | "lax" | "strict")
        })
    {
        return false;
    }
    let host = cookie.domain.trim_start_matches('.');
    let parsed = Url::parse(&format!("https://{host}/"));
    parsed.is_ok_and(|url| {
        url.host_str()
            .is_some_and(|value| value.eq_ignore_ascii_case(host))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(domain: &str) -> CookieRecord {
        CookieRecord {
            name: "session".into(),
            value: "opaque-cookie".into(),
            domain: domain.into(),
            path: "/".into(),
            secure: true,
            http_only: true,
            expires_unix: None,
            same_site: Some("lax".into()),
        }
    }

    #[test]
    fn cookie_bundle_accepts_persistent_group_or_tab_profiles_only() {
        let bundle = CookieBundle {
            schema_version: 1,
            partition_name: "psb_tab_account".into(),
            cookies: vec![cookie(".example.com")],
        };
        assert_eq!(bundle.validate(), Ok(()));
        let anonymous = CookieBundle {
            partition_name: "psb_anon_tab_private".into(),
            ..bundle
        };
        assert_eq!(anonymous.validate(), Err(CookieError::InvalidPartition));
    }

    #[test]
    fn malformed_cookie_domains_paths_and_same_site_values_are_rejected() {
        let mut bundle = CookieBundle {
            schema_version: 1,
            partition_name: "psb_group_main".into(),
            cookies: vec![cookie("example.com")],
        };
        assert_eq!(bundle.validate(), Ok(()));
        bundle.cookies[0].domain = "not a domain".into();
        assert_eq!(bundle.validate(), Err(CookieError::InvalidCookie));
        bundle.cookies[0] = cookie("example.com");
        bundle.cookies[0].path = "../outside".into();
        assert_eq!(bundle.validate(), Err(CookieError::InvalidCookie));
    }
}
