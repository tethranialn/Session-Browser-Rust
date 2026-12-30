//! Download metadata and safe filename/progress helpers.
use super::{
    library::LibraryError,
    validation::{clean_text, validate_record_id, validate_web_url},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_DOWNLOADS: usize = 2_000;
const MAX_DOWNLOAD_FILE_NAME_CHARS: usize = 180;

/// Convert a CEF/server-suggested name into a safe, portable leaf filename.
/// Path components are discarded and Windows-reserved characters/device names
/// are normalized before the value is used as a destination.
pub fn sanitize_download_file_name(value: &str) -> String {
    let leaf = value.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut cleaned = leaf
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .take(MAX_DOWNLOAD_FILE_NAME_CHARS)
        .collect::<String>();
    cleaned = cleaned.trim_matches([' ', '.']).to_owned();

    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return "download".to_owned();
    }

    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    let reserved_device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
        });
    if reserved_device {
        cleaned.insert(0, '_');
    }
    cleaned
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    InProgress,
    Paused,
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

    /// Validate deserialized download metadata before it is exposed to the UI.
    pub fn validate_and_normalize(&mut self) -> Result<(), LibraryError> {
        if self.0.len() > MAX_DOWNLOADS {
            return Err(LibraryError::LimitReached);
        }
        let mut ids = BTreeSet::new();
        for record in &mut self.0 {
            validate_record_id(&record.id)?;
            validate_web_url(&record.url)?;
            if !ids.insert(record.id.clone()) {
                return Err(LibraryError::DuplicateId);
            }
            let file_name = clean_text(&record.file_name, 240);
            if file_name.is_empty() || sanitize_download_file_name(&file_name) != file_name {
                return Err(LibraryError::InvalidRecord);
            }
            record.file_name = file_name;
        }
        Ok(())
    }

    pub fn upsert(&mut self, record: DownloadRecord) -> Result<(), LibraryError> {
        validate_record_id(&record.id)?;
        validate_web_url(&record.url)?;
        let file_name = clean_text(&record.file_name, 240);
        if file_name.is_empty() || sanitize_download_file_name(&file_name) != file_name {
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
    /// Mark transfers that were still active at the previous shutdown as failed.
    ///
    /// CEF download callbacks are process-local. After a browser restart there is
    /// no live callback that can advance those records, so keeping them in the
    /// in-progress state would leave stale entries in the downloads library.
    pub fn mark_interrupted_as_failed(&mut self) -> usize {
        let mut interrupted = 0;
        for record in &mut self.0 {
            if matches!(record.status, DownloadStatus::InProgress | DownloadStatus::Paused) {
                record.status = DownloadStatus::Failed;
                interrupted += 1;
            }
        }
        interrupted
    }

    /// Remove one library record without deleting the downloaded file.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|entry| entry.id != id);
        self.0.len() != before
    }

    /// Clear terminal records while keeping active transfers visible.
    pub fn clear_finished(&mut self) -> usize {
        let before = self.0.len();
        self.0.retain(|entry| {
            matches!(entry.status, DownloadStatus::InProgress | DownloadStatus::Paused)
        });
        before - self.0.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deserialized_downloads_reject_path_traversal_and_duplicate_ids() {
        let mut unsafe_store: DownloadStore = serde_json::from_value(serde_json::json!([
            {
                "id": "download_one",
                "url": "https://example.com/file",
                "file_name": "../outside",
                "received_bytes": 1,
                "total_bytes": 10,
                "status": "in_progress"
            }
        ]))
        .unwrap();
        assert_eq!(
            unsafe_store.validate_and_normalize(),
            Err(LibraryError::InvalidRecord)
        );

        let mut duplicates: DownloadStore = serde_json::from_value(serde_json::json!([
            {
                "id": "download_one",
                "url": "https://example.com/a",
                "file_name": "a.zip",
                "received_bytes": 1,
                "total_bytes": 10,
                "status": "in_progress"
            },
            {
                "id": "download_one",
                "url": "https://example.com/b",
                "file_name": "b.zip",
                "received_bytes": 1,
                "total_bytes": 10,
                "status": "in_progress"
            }
        ]))
        .unwrap();
        assert_eq!(
            duplicates.validate_and_normalize(),
            Err(LibraryError::DuplicateId)
        );
    }

    #[test]
    fn suggested_names_are_reduced_to_safe_portable_file_names() {
        assert_eq!(
            sanitize_download_file_name("../../report.pdf"),
            "report.pdf"
        );
        assert_eq!(sanitize_download_file_name(r"..\..\CON.txt"), "_CON.txt");
        assert_eq!(
            sanitize_download_file_name("bad:name?.zip"),
            "bad_name_.zip"
        );
        assert_eq!(sanitize_download_file_name("   ...   "), "download");
        assert_eq!(sanitize_download_file_name("LPT9.log"), "_LPT9.log");
        assert_eq!(
            sanitize_download_file_name("safe-name.txt"),
            "safe-name.txt"
        );
    }


    #[test]
    fn interrupted_downloads_become_failed_but_terminal_states_are_preserved() {
        let mut store = DownloadStore(vec![
            DownloadRecord {
                id: "download_active".into(),
                url: "https://example.com/active.zip".into(),
                file_name: "active.zip".into(),
                received_bytes: 10,
                total_bytes: Some(100),
                status: DownloadStatus::InProgress,
            },
            DownloadRecord {
                id: "download_complete".into(),
                url: "https://example.com/complete.zip".into(),
                file_name: "complete.zip".into(),
                received_bytes: 100,
                total_bytes: Some(100),
                status: DownloadStatus::Completed,
            },
            DownloadRecord {
                id: "download_cancelled".into(),
                url: "https://example.com/cancelled.zip".into(),
                file_name: "cancelled.zip".into(),
                received_bytes: 5,
                total_bytes: Some(100),
                status: DownloadStatus::Cancelled,
            },
        ]);

        assert_eq!(store.mark_interrupted_as_failed(), 1);
        assert_eq!(store.as_slice()[0].status, DownloadStatus::Failed);
        assert_eq!(store.as_slice()[1].status, DownloadStatus::Completed);
        assert_eq!(store.as_slice()[2].status, DownloadStatus::Cancelled);
        assert_eq!(store.mark_interrupted_as_failed(), 0);
    }

    #[test]
    fn clearing_finished_downloads_keeps_active_transfers_and_remove_is_reported() {
        let mut store = DownloadStore::default();
        for (id, status) in [
            ("download_active", DownloadStatus::InProgress),
            ("download_done", DownloadStatus::Completed),
            ("download_failed", DownloadStatus::Failed),
            ("download_cancelled", DownloadStatus::Cancelled),
        ] {
            store.upsert(DownloadRecord {
                id: id.into(),
                url: format!("https://example.com/{id}"),
                file_name: format!("{id}.bin"),
                received_bytes: 1,
                total_bytes: Some(2),
                status,
            }).unwrap();
        }

        assert_eq!(store.clear_finished(), 3);
        assert_eq!(store.as_slice().len(), 1);
        assert_eq!(store.as_slice()[0].id, "download_active");
        assert!(store.remove("download_active"));
        assert!(!store.remove("download_active"));
        assert!(store.as_slice().is_empty());
    }

    #[test]
    fn paused_downloads_remain_active_and_become_failed_after_restart() {
        let mut store = DownloadStore::default();
        for (id, status) in [
            ("download_active", DownloadStatus::InProgress),
            ("download_paused", DownloadStatus::Paused),
            ("download_done", DownloadStatus::Completed),
        ] {
            store.upsert(DownloadRecord {
                id: id.into(),
                url: format!("https://example.com/{id}"),
                file_name: format!("{id}.zip"),
                received_bytes: 10,
                total_bytes: Some(100),
                status,
            }).unwrap();
        }

        assert_eq!(store.clear_finished(), 1);
        assert_eq!(store.as_slice().len(), 2);
        assert_eq!(store.as_slice()[1].status, DownloadStatus::Paused);
        assert_eq!(store.mark_interrupted_as_failed(), 2);
        assert!(store.as_slice().iter().all(|record| record.status == DownloadStatus::Failed));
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
