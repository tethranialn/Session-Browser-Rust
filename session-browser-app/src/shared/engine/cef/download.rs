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
const PROGRESS_SAVE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug)]
struct DownloadReservation {
    path: PathBuf,
    marker: PathBuf,
    record_id: String,
}

#[derive(Default)]
struct DownloadHandlerState {
    reservations: HashMap<u32, DownloadReservation>,
    last_persisted: HashMap<u32, (Instant, u64)>,
}

wrap_download_handler! {
    pub(super) struct SessionDownloadHandler {
        inner: Arc<Mutex<SessionHandler>>,
        state: Arc<Mutex<DownloadHandlerState>>,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            1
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
            _callback: Option<&mut DownloadItemCallback>,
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
            } else if item.is_in_progress() != 0 {
                DownloadStatus::InProgress
            } else {
                DownloadStatus::Failed
            };
            let terminal = status != DownloadStatus::InProgress;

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
            inner.record_download(record);
        }
    }
}

fn reserve_download_target(
    suggested_name: &str,
    record_id: String,
) -> io::Result<DownloadReservation> {
    let directory = application_data_dir()?.join("Downloads");
    fs::create_dir_all(&directory)?;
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
    use super::download_record_id;

    #[test]
    fn reusing_a_cef_download_id_does_not_reuse_the_library_record_id() {
        let first = download_record_id(42);
        let second = download_record_id(42);
        assert_ne!(first, second);
    }
}
