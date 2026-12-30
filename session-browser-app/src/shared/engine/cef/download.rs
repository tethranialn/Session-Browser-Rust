//! CEF download lifecycle and collision-safe destination allocation.
use super::handler::SessionHandler;
use crate::shared::storage::application_data_dir;
use cef::*;
use session_browser_core::data::{
    downloads::sanitize_download_file_name, DownloadRecord, DownloadStatus,
};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const PROGRESS_SAVE_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DownloadControlAction {
    Pause,
    Resume,
    Cancel,
}

const PROGRESS_SAVE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug)]
struct DownloadReservation {
    path: PathBuf,
    marker: PathBuf,
    record_id: String,
}

#[derive(Default)]
pub(super) struct DownloadHandlerState {
    reservations: HashMap<u32, DownloadReservation>,
    last_persisted: HashMap<u32, (Instant, u64)>,
}

wrap_download_handler! {
    pub(super) struct SessionDownloadHandler {
        inner: Arc<Mutex<SessionHandler>>,
        tab_id: String,
        state: Arc<Mutex<DownloadHandlerState>>,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            let Some(url) = url else {
                return 0;
            };
            let raw_url = url.to_string();
            self.inner
                .lock()
                .map(|inner| if inner.can_download(&self.tab_id, &raw_url) { 1 } else { 0 })
                .unwrap_or(0)
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            let (Some(item), Some(callback)) = (download_item, callback) else {
                return 0;
            };
            let id = item.id();
            let url = CefString::from(&item.url()).to_string();
            let suggested_name = suggested_name
                .map(CefString::to_string)
                .unwrap_or_default();

            let record_id = download_record_id(id);
            let reservation = match reserve_download_target(&suggested_name, record_id) {
                Ok(reservation) => reservation,
                Err(error) => {
                    // CEF cancels this download when its continuation is not executed.
                    eprintln!("Failed to reserve a safe download destination: {error}");
                    return 0;
                }
            };

            let path_string = reservation.path.to_string_lossy().into_owned();
            let cef_path = CefString::from(path_string.as_str());
            callback.cont(Some(&cef_path), 0);

            if let Ok(mut state) = self.state.lock() {
                if let Some(previous) = state.reservations.insert(id, reservation.clone()) {
                    let _ = fs::remove_file(previous.marker);
                }
                state.last_persisted.insert(id, (Instant::now(), 0));
            }

            self.persist_record(DownloadRecord {
                id: reservation.record_id.clone(),
                url,
                file_name: file_name(&reservation.path),
                received_bytes: 0,
                total_bytes: non_negative(item.total_bytes()),
                status: DownloadStatus::InProgress,
            });
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let Some(item) = download_item else {
                return;
            };

            let id = item.id();
            let url = CefString::from(&item.url()).to_string();
            let received_bytes = non_negative(item.received_bytes()).unwrap_or_default();
            let total_bytes = non_negative(item.total_bytes());
            let status = if item.is_complete() != 0 {
                DownloadStatus::Completed
            } else if item.is_canceled() != 0 {
                DownloadStatus::Cancelled
            } else if item.is_paused() != 0 {
                DownloadStatus::Paused
            } else if item.is_in_progress() != 0 {
                DownloadStatus::InProgress
            } else {
                DownloadStatus::Failed
            };
            let terminal = !matches!(status, DownloadStatus::InProgress | DownloadStatus::Paused);

            let (name, record_id, should_persist, reservation) = {
                let Ok(mut state) = self.state.lock() else {
                    return;
                };
                let reservation = if terminal {
                    state.reservations.remove(&id)
                } else {
                    state.reservations.get(&id).cloned()
                };

                let should_persist = terminal
                    || state.last_persisted.get(&id).map_or(true, |(last_at, last_bytes)| {
                        last_at.elapsed() >= PROGRESS_SAVE_INTERVAL
                            || received_bytes.saturating_sub(*last_bytes) >= PROGRESS_SAVE_BYTES
                    });

                if should_persist && !terminal {
                    state
                        .last_persisted
                        .insert(id, (Instant::now(), received_bytes));
                }
                if terminal {
                    state.last_persisted.remove(&id);
                }

                let name = reservation
                    .as_ref()
                    .map(|entry| file_name(&entry.path))
                    .unwrap_or_else(|| {
                        let suggested = CefString::from(&item.suggested_file_name()).to_string();
                        sanitize_download_file_name(&suggested)
                    });
                let record_id = reservation
                    .as_ref()
                    .map(|entry| entry.record_id.clone())
                    .unwrap_or_else(|| download_record_id(id));
                (name, record_id, should_persist, reservation)
            };

            if let Ok(mut inner) = self.inner.lock() {
                if terminal {
                    inner.remove_download_callback(&record_id);
                } else if let Some(callback) = callback {
                    inner.remember_download_callback(record_id.clone(), callback.clone());
                }
            }

            if let Some(reservation) = reservation.filter(|_| terminal) {
                let _ = fs::remove_file(reservation.marker);
            }

            if should_persist {
                self.persist_record(DownloadRecord {
                    id: record_id,
                    url,
                    file_name: name,
                    received_bytes,
                    total_bytes,
                    status,
                });
            }
        }
    }
}

impl SessionDownloadHandler {
    fn persist_record(&self, record: DownloadRecord) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.record_download(&self.tab_id, record);
        }
    }
}

fn reserve_download_target(
    suggested_name: &str,
    record_id: String,
) -> io::Result<DownloadReservation> {
    let directory = application_data_dir()?.join("Downloads");
    reserve_download_target_in(&directory, suggested_name, record_id)
}

fn reserve_download_target_in(
    directory: &Path,
    suggested_name: &str,
    record_id: String,
) -> io::Result<DownloadReservation> {
    fs::create_dir_all(directory)?;
    let safe_name = sanitize_download_file_name(suggested_name);

    for suffix in 0..10_000_u32 {
        let candidate_name = if suffix == 0 {
            safe_name.clone()
        } else {
            add_numeric_suffix(&safe_name, suffix)
        };
        let path = directory.join(candidate_name);
        if path.exists() {
            continue;
        }

        // The marker is created atomically, so concurrent downloads in separate
        // CEF clients cannot reserve the same destination.
        let marker = directory.join(format!(
            ".{}.session-browser-reserve",
            path.file_name().and_then(|name| name.to_str()).unwrap_or("download")
        ));
        match OpenOptions::new().write(true).create_new(true).open(&marker) {
            Ok(_) => {
                if path.exists() {
                    let _ = fs::remove_file(&marker);
                    continue;
                }
                return Ok(DownloadReservation {
                    path,
                    marker,
                    record_id,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many files with the same download name",
    ))
}

fn add_numeric_suffix(file_name: &str, suffix: u32) -> String {
    let path = Path::new(file_name);
    let stem = path.file_stem().and_then(|value| value.to_str()).unwrap_or("download");
    let extension = path.extension().and_then(|value| value.to_str());
    match extension {
        Some(extension) if !extension.is_empty() => format!("{stem} ({suffix}).{extension}"),
        _ => format!("{file_name} ({suffix})"),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| "download".to_owned())
}

static NEXT_DOWNLOAD_RECORD_ID: AtomicU64 = AtomicU64::new(0);

fn download_record_id(id: u32) -> String {
    // CEF IDs can be reused after a browser restart. Include a high-resolution
    // timestamp and process-local sequence so old library entries are not
    // overwritten by downloads from a later session.
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_DOWNLOAD_RECORD_ID.fetch_add(1, Ordering::Relaxed);
    format!("cef_{timestamp:x}_{id:x}_{sequence:x}")
}

fn non_negative(value: i64) -> Option<u64> {
    u64::try_from(value).ok()
}

#[cfg(test)]
mod tests {
    use super::{
        add_numeric_suffix, download_record_id, file_name, reserve_download_target_in,
    };
    use std::{fs, path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

    fn test_directory(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "session-browser-download-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn reusing_a_cef_download_id_does_not_reuse_the_library_record_id() {
        let first = download_record_id(42);
        let second = download_record_id(42);
        assert_ne!(first, second);
        assert!(first.starts_with("cef_"));
    }

    #[test]
    fn simultaneous_downloads_reserve_different_names_atomically() {
        let directory = test_directory("parallel");
        let first = reserve_download_target_in(&directory, "report.pdf", "record_a".into())
            .unwrap();
        let second = reserve_download_target_in(&directory, "report.pdf", "record_b".into())
            .unwrap();

        assert_eq!(file_name(&first.path), "report.pdf");
        assert_eq!(file_name(&second.path), "report (1).pdf");
        assert!(first.marker.is_file());
        assert!(second.marker.is_file());
        assert_ne!(first.record_id, second.record_id);

        fs::remove_file(first.marker).unwrap();
        fs::remove_file(second.marker).unwrap();
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn existing_files_are_never_overwritten() {
        let directory = test_directory("existing");
        fs::write(directory.join("report.pdf"), b"keep existing contents").unwrap();

        let reservation =
            reserve_download_target_in(&directory, "report.pdf", "record_c".into()).unwrap();

        assert_eq!(file_name(&reservation.path), "report (1).pdf");
        assert_eq!(
            fs::read(directory.join("report.pdf")).unwrap(),
            b"keep existing contents"
        );

        fs::remove_file(reservation.marker).unwrap();
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reserved_names_remain_safe_when_building_collision_suffixes() {
        assert_eq!(add_numeric_suffix("_CON.txt", 1), "_CON (1).txt");
        assert_eq!(add_numeric_suffix("archive", 2), "archive (2)");
    }
}
