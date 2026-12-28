//! Crash-tolerant JSON persistence primitives.
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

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

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut temp_name = path.file_name().unwrap_or_default().to_os_string();
    temp_name.push(format!(".tmp-{}-{timestamp}", std::process::id()));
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
            if backup.exists() {
                fs::remove_file(&backup)?;
            }
            fs::copy(path, &backup)?;
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(&backup)?
                .sync_all()?;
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

pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    atomic_write_bytes(path, &bytes)
}

/// Read primary JSON, falling back to .bak and .previous copies.
/// Corrupt source files are never deleted or overwritten by this function.
pub fn read_json_with_backup<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let mut last_error = None;
    for candidate in [
        path.to_path_buf(),
        sidecar(path, ".bak"),
        sidecar(path, ".previous"),
    ] {
        if !candidate.exists() {
            continue;
        }
        match fs::read(&candidate)
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(io::Error::other))
        {
            Ok(value) => return Ok(value),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Deserialize, PartialEq, Serialize)]
    struct State {
        tabs: Vec<String>,
    }

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "session-browser-persistence-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn atomic_write_round_trips_json_and_keeps_previous_copy() {
        let dir = temp_dir();
        let file = dir.join("state.json");
        atomic_write_json(
            &file,
            &State {
                tabs: vec!["one".into()],
            },
        )
        .unwrap();
        atomic_write_json(
            &file,
            &State {
                tabs: vec!["two".into()],
            },
        )
        .unwrap();
        let current: State = read_json_with_backup(&file).unwrap();
        let backup: State = read_json_with_backup(&sidecar(&file, ".bak")).unwrap();
        assert_eq!(current.tabs, vec!["two"]);
        assert_eq!(backup.tabs, vec!["one"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_primary_falls_back_to_last_valid_backup() {
        let dir = temp_dir();
        let file = dir.join("state.json");
        atomic_write_json(
            &file,
            &State {
                tabs: vec!["safe".into()],
            },
        )
        .unwrap();
        atomic_write_json(
            &file,
            &State {
                tabs: vec!["latest".into()],
            },
        )
        .unwrap();
        fs::write(&file, b"{ truncated").unwrap();
        let restored: State = read_json_with_backup(&file).unwrap();
        assert_eq!(restored.tabs, vec!["safe"]);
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
