//! Shared validators for browser-owned data records.
use super::library::LibraryError;
use url::Url;

pub(super) fn validate_record_id(value: &str) -> Result<(), LibraryError> {
    if value.is_empty()
        || value.len() > 96
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(LibraryError::InvalidId);
    }
    Ok(())
}

pub(super) fn validate_web_url(value: &str) -> Result<(), LibraryError> {
    let url = Url::parse(value).map_err(|_| LibraryError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(LibraryError::InvalidUrl);
    }
    Ok(())
}

pub(super) fn clean_text(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}
