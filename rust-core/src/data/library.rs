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
