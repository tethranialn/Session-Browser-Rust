//! Browser-owned bookmarks, history, and download metadata.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use url::Url;

const MAX_BOOKMARKS: usize = 20_000;
const MAX_HISTORY: usize = 10_000;
const MAX_DOWNLOADS: usize = 2_000;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bookmark {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BookmarkStore(Vec<Bookmark>);

impl BookmarkStore {
    pub fn as_slice(&self) -> &[Bookmark] {
        &self.0
    }
    pub fn add(&mut self, bookmark: Bookmark) -> Result<(), LibraryError> {
        validate_record_id(&bookmark.id)?;
        validate_web_url(&bookmark.url)?;
        if self.0.len() >= MAX_BOOKMARKS {
            return Err(LibraryError::LimitReached);
        }
        if self.0.iter().any(|existing| existing.id == bookmark.id) {
            return Err(LibraryError::DuplicateId);
        }
        self.0.push(Bookmark {
            title: clean_text(&bookmark.title, 300),
            folder: bookmark
                .folder
                .map(|value| clean_text(&value, 120))
                .filter(|value| !value.is_empty()),
            ..bookmark
        });
        Ok(())
    }
    pub fn remove(&mut self, id: &str) -> Result<Bookmark, LibraryError> {
        let index = self
            .0
            .iter()
            .position(|entry| entry.id == id)
            .ok_or(LibraryError::NotFound)?;
        Ok(self.0.remove(index))
    }
    pub fn reorder(&mut self, ids: &[String]) -> Result<(), LibraryError> {
        if ids.len() != self.0.len() {
            return Err(LibraryError::InvalidOrder);
        }
        let expected: BTreeSet<_> = self.0.iter().map(|entry| entry.id.as_str()).collect();
        let received: BTreeSet<_> = ids.iter().map(String::as_str).collect();
        if expected != received || received.len() != ids.len() {
            return Err(LibraryError::InvalidOrder);
        }
        let mut by_id = self
            .0
            .drain(..)
            .map(|entry| (entry.id.clone(), entry))
            .collect::<std::collections::BTreeMap<_, _>>();
        self.0 = ids
            .iter()
            .map(|id| by_id.remove(id).expect("validated bookmark order"))
            .collect();
        Ok(())
    }
}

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
    pub fn record(&mut self, url: &str, title: &str, visited_at: i64) -> Result<(), LibraryError> {
        validate_web_url(url)?;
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
            .sort_by(|left, right| right.visited_at.cmp(&left.visited_at));
        self.0.truncate(MAX_HISTORY);
        Ok(())
    }
    pub fn suggestions(&self, query: &str, limit: usize) -> Vec<&HistoryEntry> {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        self.0
            .iter()
            .filter(|entry| {
                entry.url.to_ascii_lowercase().contains(&query)
                    || entry.title.to_ascii_lowercase().contains(&query)
            })
            .take(limit.min(20))
            .collect()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    InProgress,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadRecord {
    pub id: String,
    pub url: String,
    pub file_name: String,
    pub received_bytes: u64,
    pub total_bytes: Option<u64>,
    pub status: DownloadStatus,
}
impl DownloadRecord {
    pub fn progress(&self) -> Option<f32> {
        let total = self.total_bytes.filter(|value| *value > 0)?;
        Some((self.received_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DownloadStore(Vec<DownloadRecord>);

impl DownloadStore {
    pub fn as_slice(&self) -> &[DownloadRecord] {
        &self.0
    }
    pub fn upsert(&mut self, record: DownloadRecord) -> Result<(), LibraryError> {
        validate_record_id(&record.id)?;
        validate_web_url(&record.url)?;
        let file_name = clean_text(&record.file_name, 240);
        if file_name.is_empty() || file_name.contains('/') || file_name.contains('\\') {
            return Err(LibraryError::InvalidRecord);
        }
        let mut record = record;
        record.file_name = file_name;
        if let Some(existing) = self.0.iter_mut().find(|entry| entry.id == record.id) {
            *existing = record;
        } else {
            if self.0.len() >= MAX_DOWNLOADS {
                self.0.remove(0);
            }
            self.0.push(record);
        }
        Ok(())
    }
    pub fn remove(&mut self, id: &str) {
        self.0.retain(|entry| entry.id != id);
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_reject_unsafe_urls_and_reorder_without_loss() {
        let mut store = BookmarkStore::default();
        assert_eq!(
            store.add(Bookmark {
                id: "one".into(),
                title: "One".into(),
                url: "javascript:alert(1)".into(),
                folder: None
            }),
            Err(LibraryError::InvalidUrl)
        );
        store
            .add(Bookmark {
                id: "one".into(),
                title: "One".into(),
                url: "https://example.com".into(),
                folder: None,
            })
            .unwrap();
        store
            .add(Bookmark {
                id: "two".into(),
                title: "Two".into(),
                url: "https://example.org".into(),
                folder: None,
            })
            .unwrap();
        store.reorder(&["two".into(), "one".into()]).unwrap();
        assert_eq!(store.as_slice()[0].id, "two");
        assert_eq!(
            store.reorder(&["two".into(), "two".into()]),
            Err(LibraryError::InvalidOrder)
        );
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

    #[test]
    fn download_progress_is_bounded_and_file_names_cannot_escape() {
        let record = DownloadRecord {
            id: "download1".into(),
            url: "https://example.com/file".into(),
            file_name: "file.zip".into(),
            received_bytes: 150,
            total_bytes: Some(100),
            status: DownloadStatus::Completed,
        };
        assert_eq!(record.progress(), Some(1.0));
        let mut store = DownloadStore::default();
        let mut unsafe_record = record.clone();
        unsafe_record.file_name = "../outside".into();
        assert_eq!(
            store.upsert(unsafe_record),
            Err(LibraryError::InvalidRecord)
        );
        store.upsert(record).unwrap();
        assert_eq!(store.as_slice().len(), 1);
    }
}
