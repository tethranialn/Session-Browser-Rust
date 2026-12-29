//! Crash-tolerant JSON persistence primitives with explicit recovery provenance.
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonRecoverySource {
    Primary,
    Backup,
    Previous,
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

fn sync_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        if let Ok(directory) = File::open(parent) {
            let _ = directory.sync_all();
        }
    }
}

fn atomic_write_bytes_inner(path: &Path, bytes: &[u8], rotate_backup: bool) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // Timestamps may collide at filesystem clock resolution, especially on
    // Windows. Add a process-local sequence for concurrent atomic writes.
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut temp_name = path.file_name().unwrap_or_default().to_os_string();
    temp_name.push(format!(
        ".tmp-{}-{timestamp}-{sequence}",
        std::process::id()
    ));
    let temp_path = parent.join(temp_name);

    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);

        let previous = sidecar(path, ".previous");
        let backup = sidecar(path, ".bak");
        let had_original = path.exists();
        if had_original {
            if rotate_backup {
                if backup.exists() {
                    fs::remove_file(&backup)?;
                }
                fs::copy(path, &backup)?;
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&backup)?
                    .sync_all()?;
            }
            if previous.exists() {
                fs::remove_file(&previous)?;
            }
            fs::rename(path, &previous)?;
        }

        if let Err(error) = fs::rename(&temp_path, path) {
            if had_original && previous.exists() {
                let _ = fs::rename(&previous, path);
            }
            return Err(error);
        }

        if previous.exists() {
            fs::remove_file(previous)?;
        }
        sync_parent(path);
        Ok(())
    })();

    if result.is_err() && temp_path.exists() {
        let _ = fs::remove_file(temp_path);
    }
    result
}

/// Atomically replace bytes, rotating the previous primary file into its backup.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_bytes_inner(path, bytes, true)
}

pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    atomic_write_bytes(path, &bytes)
}

/// Atomically promote a validated backup to the primary file without replacing
/// the known-good backup with a corrupt primary file.
pub fn atomic_write_json_preserving_backup<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    atomic_write_bytes_inner(path, &bytes, false)
}

/// Read the primary JSON file, falling back to backup and previous copies,
/// and report which copy was used. Source files are never mutated by this call.
/// Read JSON candidates in priority order and apply domain validation before
/// accepting one. A syntactically valid but semantically invalid primary must
/// not prevent recovery from a known-good backup.
pub fn read_json_with_backup_source_validated<T, F>(
    path: &Path,
    mut validate: F,
) -> io::Result<(T, JsonRecoverySource)>
where
    T: DeserializeOwned,
    F: FnMut(&mut T) -> Result<(), String>,
{
    let candidates = [
        (path.to_path_buf(), JsonRecoverySource::Primary),
        (sidecar(path, ".bak"), JsonRecoverySource::Backup),
        (sidecar(path, ".previous"), JsonRecoverySource::Previous),
    ];
    let mut last_error = None;

    for (candidate, source) in candidates {
        if !candidate.exists() {
            continue;
        }

        let candidate_result = fs::read(&candidate)
            .and_then(|bytes| serde_json::from_slice::<T>(&bytes).map_err(io::Error::other));
        match candidate_result {
            Ok(mut value) => match validate(&mut value) {
                Ok(()) => return Ok((value, source)),
                Err(error) => {
                    last_error = Some(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{} failed state validation: {error}", candidate.display()),
                    ));
                }
            },
            Err(error) => last_error = Some(error),
        }
    }

    Err(last_error.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no valid primary or backup JSON file exists",
        )
    }))
}

pub fn read_json_with_backup_source<T: DeserializeOwned>(
    path: &Path,
) -> io::Result<(T, JsonRecoverySource)> {
    read_json_with_backup_source_validated(path, |_| Ok(()))
}

pub fn read_json_with_backup<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    read_json_with_backup_source(path).map(|(value, _source)| value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    #[derive(Debug, Deserialize, PartialEq, Serialize)]
    struct State {
        tabs: Vec<String>,
    }

    fn state(name: &str) -> State {
        State {
            tabs: vec![name.to_owned()],
        }
    }

    fn temp_dir() -> PathBuf {
        let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "session-browser-persistence-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn atomic_write_round_trips_json_and_keeps_previous_copy() {
        let dir = temp_dir();
        let file = dir.join("state.json");
        atomic_write_json(&file, &state("one")).unwrap();
        atomic_write_json(&file, &state("two")).unwrap();
        let current: State = read_json_with_backup(&file).unwrap();
        let backup: State = read_json_with_backup(&sidecar(&file, ".bak")).unwrap();
        assert_eq!(current.tabs, vec!["two"]);
        assert_eq!(backup.tabs, vec!["one"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_primary_falls_back_to_last_valid_backup_and_reports_source() {
        let dir = temp_dir();
        let file = dir.join("state.json");
        atomic_write_json(&file, &state("safe")).unwrap();
        atomic_write_json(&file, &state("latest")).unwrap();
        fs::write(&file, b"{ truncated").unwrap();
        let (restored, source): (State, JsonRecoverySource) =
            read_json_with_backup_source(&file).unwrap();
        assert_eq!(restored.tabs, vec!["safe"]);
        assert_eq!(source, JsonRecoverySource::Backup);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn promoting_a_recovered_state_preserves_the_known_good_backup() {
        let dir = temp_dir();
        let file = dir.join("state.json");
        atomic_write_json(&file, &state("safe")).unwrap();
        atomic_write_json(&file, &state("newer")).unwrap();
        fs::write(&file, b"{ corrupted primary").unwrap();

        let (recovered, source): (State, JsonRecoverySource) =
            read_json_with_backup_source(&file).unwrap();
        assert_eq!(source, JsonRecoverySource::Backup);
        atomic_write_json_preserving_backup(&file, &recovered).unwrap();

        let current: State = read_json_with_backup(&file).unwrap();
        let backup: State = read_json_with_backup(&sidecar(&file, ".bak")).unwrap();
        assert_eq!(current.tabs, vec!["safe"]);
        assert_eq!(backup.tabs, vec!["safe"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn semantic_validation_falls_back_to_the_last_known_good_backup() {
        let dir = temp_dir();
        let file = dir.join("state.json");
        atomic_write_json(&file, &state("safe")).unwrap();
        atomic_write_json(&file, &state("latest")).unwrap();

        let (restored, source): (State, JsonRecoverySource) =
            read_json_with_backup_source_validated::<State, _>(&file, |candidate| {
                if candidate.tabs.iter().any(|tab| tab == "latest") {
                    Err("test state rejected".to_owned())
                } else {
                    Ok(())
                }
            })
            .unwrap();

        assert_eq!(restored.tabs, vec!["safe"]);
        assert_eq!(source, JsonRecoverySource::Backup);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_backup_is_not_treated_as_valid_state() {
        let dir = temp_dir();
        let file = dir.join("state.json");
        fs::write(sidecar(&file, ".bak"), b"not-json").unwrap();
        assert!(read_json_with_backup::<State>(&file).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
