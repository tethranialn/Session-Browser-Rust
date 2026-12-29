//! Aggregated browser data stores and their common errors.
use super::{bookmarks::BookmarkStore, downloads::DownloadStore, history::HistoryStore};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibrarySuggestion {
    pub url: String,
    pub title: String,
}

impl BrowserLibrary {
    /// Combine bookmarks and recent history for address-bar suggestions.
    /// Bookmarks take precedence when the same URL appears in both stores.
    pub fn suggestions(&self, query: &str, limit: usize) -> Vec<LibrarySuggestion> {
        let query = query.trim().to_lowercase();
        let limit = limit.min(300);
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }

        let mut seen = BTreeSet::new();
        let mut suggestions = Vec::new();
        for bookmark in self.bookmarks.as_slice() {
            if (bookmark.url.to_lowercase().contains(&query)
                || bookmark.title.to_lowercase().contains(&query))
                && seen.insert(bookmark.url.clone())
            {
                suggestions.push(LibrarySuggestion {
                    url: bookmark.url.clone(),
                    title: bookmark.title.clone(),
                });
                if suggestions.len() == limit {
                    return suggestions;
                }
            }
        }

        for entry in self.history.as_slice() {
            if (entry.url.to_lowercase().contains(&query)
                || entry.title.to_lowercase().contains(&query))
                && seen.insert(entry.url.clone())
            {
                suggestions.push(LibrarySuggestion {
                    url: entry.url.clone(),
                    title: entry.title.clone(),
                });
                if suggestions.len() == limit {
                    break;
                }
            }
        }
        suggestions
    }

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


#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::bookmarks::Bookmark;

    #[test]
    fn suggestions_merge_bookmarks_and_history_without_duplicate_urls() {
        let mut library = BrowserLibrary::default();
        library.bookmarks.add(Bookmark {
            id: "bookmark_one".into(),
            title: "Example page".into(),
            url: "https://example.com/".into(),
            folder: None,
        }).unwrap();
        library.history.record("https://example.com/", "Recent title", 20).unwrap();
        library.history.record("https://example.org/", "Example docs", 10).unwrap();

        let suggestions = library.suggestions("EXAMPLE", 10);
        assert_eq!(suggestions.len(), 2);
        assert_eq!(suggestions[0].url, "https://example.com/");
        assert_eq!(suggestions[0].title, "Example page");
        assert_eq!(suggestions[1].url, "https://example.org/");
        assert!(library.suggestions("  ", 10).is_empty());
        assert!(library.suggestions("example", 0).is_empty());

        for index in 0..25 {
            library.history.record(
                &format!("https://history.example/{index}"),
                &format!("HistoryItem {index}"),
                index,
            ).unwrap();
        }
        assert_eq!(library.suggestions("historyitem", 25).len(), 25);
    }
}
