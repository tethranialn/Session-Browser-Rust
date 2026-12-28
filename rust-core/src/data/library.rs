//! Aggregated browser data stores and their common errors.
use super::{bookmarks::BookmarkStore, downloads::DownloadStore, history::HistoryStore};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserLibrary {
    #[serde(default)]
    pub bookmarks: BookmarkStore,
    #[serde(default)]
    pub history: HistoryStore,
    #[serde(default)]
    pub downloads: DownloadStore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibraryError {
    InvalidId,
    InvalidUrl,
    InvalidRecord,
    DuplicateId,
    NotFound,
    LimitReached,
    InvalidOrder,
}

fn validate_record_id(value: &str) -> Result<(), LibraryError> {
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
fn validate_web_url(value: &str) -> Result<(), LibraryError> {
    let url = Url::parse(value).map_err(|_| LibraryError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(LibraryError::InvalidUrl);
    }
    Ok(())
}
fn clean_text(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

