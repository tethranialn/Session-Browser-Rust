//! Aggregated browser data stores and their common errors.
use super::{bookmarks::BookmarkStore, downloads::DownloadStore, history::HistoryStore};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserLibrary {
    #[serde(default)]
    pub bookmarks: BookmarkStore,
    #[serde(default)]
    pub history: HistoryStore,
    #[serde(default)]
    pub downloads: DownloadStore,
}

impl BrowserLibrary {
    /// Validate all library sections after loading JSON or importing a backup.
    pub fn validate_and_normalize(&mut self) -> Result<(), LibraryError> {
        self.bookmarks.validate_and_normalize()?;
        self.history.validate_and_normalize()?;
        self.downloads.validate_and_normalize()?;
        Ok(())
    }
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
