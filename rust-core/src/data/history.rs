//! Recently visited page records and suggestions.
use super::{
    library::LibraryError,
    validation::{clean_text, validate_web_url},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_HISTORY: usize = 10_000;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visited_at: i64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HistoryStore(Vec<HistoryEntry>);

impl HistoryStore {
    pub fn as_slice(&self) -> &[HistoryEntry] {
        &self.0
    }

    /// Validate deserialized history and restore newest-first ordering.
    pub fn validate_and_normalize(&mut self) -> Result<(), LibraryError> {
        if self.0.len() > MAX_HISTORY {
            return Err(LibraryError::LimitReached);
        }
        let mut urls = BTreeSet::new();
        for entry in &mut self.0 {
            validate_web_url(&entry.url)?;
            if entry.visited_at < 0 || !urls.insert(entry.url.clone()) {
                return Err(LibraryError::InvalidRecord);
            }
            entry.title = clean_text(&entry.title, 300);
        }
        self.0
            .sort_by_key(|entry| std::cmp::Reverse(entry.visited_at));
        Ok(())
    }

    /// Update the display title for a previously visited URL without changing
    /// its visit timestamp or its position in newest-first ordering.
    pub fn update_title(&mut self, url: &str, title: &str) -> Result<bool, LibraryError> {
        validate_web_url(url)?;
        if let Some(entry) = self.0.iter_mut().find(|entry| entry.url == url) {
            entry.title = clean_text(title, 300);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn record(&mut self, url: &str, title: &str, visited_at: i64) -> Result<(), LibraryError> {
        validate_web_url(url)?;
        if visited_at < 0 {
            return Err(LibraryError::InvalidRecord);
        }
        if let Some(existing) = self.0.iter_mut().find(|entry| entry.url == url) {
            existing.title = clean_text(title, 300);
            existing.visited_at = visited_at;
        } else {
            self.0.push(HistoryEntry {
                url: url.to_owned(),
                title: clean_text(title, 300),
                visited_at,
            });
        }
        self.0
            .sort_by_key(|entry| std::cmp::Reverse(entry.visited_at));
        self.0.truncate(MAX_HISTORY);
        Ok(())
    }
    pub fn suggestions(&self, query: &str, limit: usize) -> Vec<&HistoryEntry> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        self.0
            .iter()
            .filter(|entry| {
                entry.url.to_lowercase().contains(&query)
                    || entry.title.to_lowercase().contains(&query)
            })
            .take(limit.min(20))
            .collect()
    }
    /// Remove entries visited at or after the given Unix timestamp (inclusive).
    /// Returns the number of removed entries. Negative timestamps are invalid.
    pub fn clear_since(&mut self, since: i64) -> Result<usize, LibraryError> {
        if since < 0 {
            return Err(LibraryError::InvalidRecord);
        }
        let before = self.0.len();
        self.0.retain(|entry| entry.visited_at < since);
        Ok(before - self.0.len())
    }

    /// Remove one visited URL from history without changing bookmarks.
    pub fn remove(&mut self, url: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|entry| entry.url != url);
        self.0.len() != before
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deserialized_history_rejects_invalid_urls_negative_timestamps_and_duplicates() {
        let mut invalid_url: HistoryStore = serde_json::from_value(serde_json::json!([
            {"url":"file:///etc/passwd","title":"File","visited_at":1}
        ]))
        .unwrap();
        assert_eq!(
            invalid_url.validate_and_normalize(),
            Err(LibraryError::InvalidUrl)
        );

        let mut negative_timestamp: HistoryStore = serde_json::from_value(serde_json::json!([
            {"url":"https://example.com/","title":"Example","visited_at":-1}
        ]))
        .unwrap();
        assert_eq!(
            negative_timestamp.validate_and_normalize(),
            Err(LibraryError::InvalidRecord)
        );

        let mut duplicate_urls: HistoryStore = serde_json::from_value(serde_json::json!([
            {"url":"https://example.com/","title":"First","visited_at":1},
            {"url":"https://example.com/","title":"Second","visited_at":2}
        ]))
        .unwrap();
        assert_eq!(
            duplicate_urls.validate_and_normalize(),
            Err(LibraryError::InvalidRecord)
        );
    }

    #[test]
    fn suggestions_match_unicode_titles_without_case_sensitivity() {
        let mut store = HistoryStore::default();
        store.record("https://example.com/", "Новости Москвы", 1).unwrap();
        assert_eq!(store.suggestions("МОСКВЫ", 5).len(), 1);
        assert!(store.suggestions("  ", 5).is_empty());
        assert!(store.suggestions("Новости", 0).is_empty());
    }

    #[test]
    fn clear_since_preserves_older_entries_and_rejects_negative_time() {
        let mut store = HistoryStore::default();
        store.record("https://example.com/a", "A", 10).unwrap();
        store.record("https://example.com/b", "B", 20).unwrap();
        assert_eq!(store.clear_since(-1), Err(LibraryError::InvalidRecord));
        assert_eq!(store.as_slice().len(), 2);
        assert_eq!(store.clear_since(20), Ok(1));
        assert_eq!(store.as_slice()[0].visited_at, 10);
        assert_eq!(store.clear_since(20), Ok(0));
        assert_eq!(store.clear_since(0), Ok(1));
    }

    #[test]
    fn title_updates_preserve_the_original_visit_timestamp() {
        let mut store = HistoryStore::default();
        store.record("https://example.com/app", "Loading", 100).unwrap();
        assert_eq!(
            store.update_title("https://example.com/app", "Workspace"),
            Ok(true)
        );
        assert_eq!(store.as_slice()[0].title, "Workspace");
        assert_eq!(store.as_slice()[0].visited_at, 100);
        assert_eq!(
            store.update_title("https://missing.example/", "Missing"),
            Ok(false)
        );
        assert_eq!(
            store.update_title("javascript:alert(1)", "Unsafe"),
            Err(LibraryError::InvalidUrl)
        );
    }

    #[test]
    fn remove_deletes_only_the_requested_history_url() {
        let mut store = HistoryStore::default();
        store.record("https://example.com/a", "A", 10).unwrap();
        store.record("https://example.com/b", "B", 20).unwrap();
        assert!(store.remove("https://example.com/a"));
        assert!(!store.remove("https://example.com/a"));
        assert_eq!(store.as_slice().len(), 1);
        assert_eq!(store.as_slice()[0].url, "https://example.com/b");
    }

    #[test]
    fn history_updates_duplicate_urls_and_returns_recent_suggestions() {
        let mut store = HistoryStore::default();
        store.record("https://example.com/a", "First", 1).unwrap();
        store.record("https://example.com/b", "Second", 2).unwrap();
        store.record("https://example.com/a", "Updated", 3).unwrap();
        assert_eq!(store.as_slice().len(), 2);
        assert_eq!(store.as_slice()[0].title, "Updated");
        assert_eq!(store.suggestions("example.com", 5).len(), 2);
        store.clear();
        assert!(store.as_slice().is_empty());
    }
}
