//! Download metadata and safe filename/progress helpers.
use super::{
    library::LibraryError,
    validation::{clean_text, validate_record_id, validate_web_url},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_DOWNLOADS: usize = 2_000;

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
            if file_name.is_empty() || file_name.contains('/') || file_name.contains('\\') {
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
