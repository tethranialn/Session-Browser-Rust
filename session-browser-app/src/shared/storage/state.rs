//! Durable state-file access for the Rust browser profile.
use super::backup::{BackupOptions, BackupService};
use session_browser_core::{
    accounts::AccountStore,
    backup::BackupError,
    core::{
        persistence::{
            atomic_write_json, atomic_write_json_preserving_backup,
            read_json_with_backup_source_validated, JsonRecoverySource,
        },
        settings::BrowserSettings,
        state::{APPLICATION_STATE_VERSION, PersistedApplicationState},
    },
    library::BrowserLibrary,
    permissions::PermissionStore,
    workspace::BrowserWorkspace,
    GroupKind,
};
use std::{
    error::Error,
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct ApplicationStateStore {
    state_file: PathBuf,
    recovered_from_backup: bool,
}

impl ApplicationStateStore {
    pub fn new(state_file: impl Into<PathBuf>) -> Self {
        Self {
            state_file: state_file.into(),
            recovered_from_backup: false,
        }
    }

    pub fn state_file(&self) -> &Path {
        &self.state_file
    }

    /// Load the newest valid state. A missing file creates a default workspace;
    /// a corrupt file is an error and is deliberately never overwritten.
    pub fn load_or_create_default(&mut self) -> Result<PersistedApplicationState, Box<dyn Error>> {
        match read_json_with_backup_source_validated::<PersistedApplicationState, _>(
            &self.state_file,
            |state| {
                state
                    .validate_and_normalize()
                    .map_err(|error| format!("{error:?}"))
            },
        ) {
            Ok((state, source)) => {
                self.recovered_from_backup = source != JsonRecoverySource::Primary;
                Ok(state)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.recovered_from_backup = false;
                let state = default_state()?;
                self.save(&state)?;
                Ok(state)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&mut self, state: &PersistedApplicationState) -> io::Result<()> {
        let result = if self.recovered_from_backup {
            atomic_write_json_preserving_backup(&self.state_file, state)
        } else {
            atomic_write_json(&self.state_file, state)
        };
        if result.is_ok() {
            self.recovered_from_backup = false;
        }
        result
    }

    pub fn export_backup(
        &self,
        state: &PersistedApplicationState,
        password: &str,
        options: BackupOptions,
    ) -> Result<Vec<u8>, BackupError> {
        BackupService::export_encrypted(state, password, options)
    }

    /// Import a fully decrypted and validated backup before replacing the
    /// current state file. Failed authentication or validation never touches disk.
    pub fn restore_backup(
        &mut self,
        encrypted_backup: &[u8],
        password: &str,
    ) -> Result<PersistedApplicationState, Box<dyn Error>> {
        let restored = BackupService::import_encrypted(encrypted_backup, password)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("backup import failed: {error:?}")))?;
        self.save(&restored)?;
        Ok(restored)
    }
}

fn default_state() -> Result<PersistedApplicationState, Box<dyn Error>> {
    let mut workspace = BrowserWorkspace::default();
    workspace.create_group("group_main", GroupKind::NormalBrowser, None)?;
    workspace.create_tab("group_main", "tab_main", false)?;

    Ok(PersistedApplicationState {
        schema_version: APPLICATION_STATE_VERSION,
        workspace: workspace.snapshot_for_persistence(),
        settings: BrowserSettings::default(),
        permissions: PermissionStore::default(),
        accounts: AccountStore::default(),
        library: BrowserLibrary::default(),
    })
}

/// Per-user data root, deliberately distinct from the Electron application's data.
pub fn application_data_dir() -> io::Result<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is not set"))?;

    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?
        .join("Library")
        .join("Application Support");

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".local").join("share"))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "neither XDG_DATA_HOME nor HOME is set",
            )
        })?;

    Ok(base.join("Session Browser").join("Rust"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use session_browser_core::core::persistence::read_json_with_backup;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEST_STORE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn test_store() -> (ApplicationStateStore, PathBuf) {
        let sequence = TEST_STORE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!(
            "session-browser-state-store-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        (ApplicationStateStore::new(root.join("state.json")), root)
    }

    #[test]
    fn missing_state_creates_a_default_workspace_once() {
        let (mut store, root) = test_store();
        let state = store.load_or_create_default().unwrap();
        assert_eq!(state.workspace.groups.len(), 1);
        assert_eq!(state.workspace.groups[0].tabs.len(), 1);
        assert!(store.state_file().exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_state_is_reported_without_replacing_the_original_file() {
        let (mut store, root) = test_store();
        fs::create_dir_all(&root).unwrap();
        fs::write(store.state_file(), b"{ truncated").unwrap();
        assert!(store.load_or_create_default().is_err());
        assert_eq!(fs::read(store.state_file()).unwrap(), b"{ truncated");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn saving_after_recovery_keeps_the_known_good_backup() {
        let (mut store, root) = test_store();
        let initial = store.load_or_create_default().unwrap();
        let mut newer = initial.clone();
        newer.settings.language = "en".into();
        store.save(&newer).unwrap();
        fs::write(store.state_file(), b"{ damaged primary").unwrap();

        let mut restored = store.load_or_create_default().unwrap();
        assert_eq!(restored.settings.language, "ru");
        restored.settings.language = "en".into();
        store.save(&restored).unwrap();

        let backup: PersistedApplicationState =
            read_json_with_backup(&store.state_file().with_file_name("state.json.bak")).unwrap();
        let primary: PersistedApplicationState =
            read_json_with_backup(store.state_file()).unwrap();
        assert_eq!(backup.settings.language, "ru");
        assert_eq!(primary.settings.language, "en");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn restore_backup_validates_before_replacing_the_current_state_file() {
        let (mut store, root) = test_store();
        let original = store.load_or_create_default().unwrap();
        let encrypted = store
            .export_backup(&original, "a-long-backup-password", BackupOptions::default())
            .unwrap();

        let mut changed = original.clone();
        changed.settings.language = "en".into();
        store.save(&changed).unwrap();
        let before_invalid_restore = fs::read(store.state_file()).unwrap();

        assert!(store
            .restore_backup(&encrypted, "incorrect-password")
            .is_err());
        assert_eq!(fs::read(store.state_file()).unwrap(), before_invalid_restore);

        let restored = store
            .restore_backup(&encrypted, "a-long-backup-password")
            .unwrap();
        assert_eq!(restored.settings.language, "ru");
        assert_eq!(store.load_or_create_default().unwrap().settings.language, "ru");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn semantically_invalid_primary_recovers_from_valid_backup() {
        let (mut store, root) = test_store();
        let initial = store.load_or_create_default().unwrap();
        let mut newer = initial.clone();
        newer.settings.language = "en".into();
        store.save(&newer).unwrap();

        let mut primary: serde_json::Value =
            serde_json::from_slice(&fs::read(store.state_file()).unwrap()).unwrap();
        primary["schema_version"] = serde_json::json!(999);
        fs::write(store.state_file(), serde_json::to_vec(&primary).unwrap()).unwrap();

        let restored = store.load_or_create_default().unwrap();
        assert_eq!(restored.settings.language, "ru");
        assert_eq!(restored.schema_version, APPLICATION_STATE_VERSION);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unsafe_saved_tab_url_recovers_from_a_valid_backup() {
        let (mut store, root) = test_store();
        let initial = store.load_or_create_default().unwrap();
        let mut saved = initial.clone();
        saved.workspace.groups[0].tabs[0].url = Some("https://example.com/".into());
        saved.workspace.groups[0].tabs[0].title = "Example".into();
        store.save(&saved).unwrap();

        let mut primary: serde_json::Value =
            serde_json::from_slice(&fs::read(store.state_file()).unwrap()).unwrap();
        primary["workspace"]["groups"][0]["tabs"][0]["url"] =
            serde_json::json!("javascript:alert(1)");
        fs::write(store.state_file(), serde_json::to_vec(&primary).unwrap()).unwrap();

        let restored = store.load_or_create_default().unwrap();
        assert_eq!(restored.workspace.groups[0].tabs[0].url, None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn invalid_library_record_recovers_from_a_valid_backup() {
        let (mut store, root) = test_store();
        let initial = store.load_or_create_default().unwrap();
        let mut saved = initial.clone();
        saved.library.bookmarks = serde_json::from_value(serde_json::json!([
            {
                "id": "bookmark_safe",
                "title": "Safe",
                "url": "https://example.com/",
                "folder": null
            }
        ]))
        .unwrap();
        store.save(&saved).unwrap();

        let mut primary: serde_json::Value =
            serde_json::from_slice(&fs::read(store.state_file()).unwrap()).unwrap();
        primary["library"]["bookmarks"][0]["url"] =
            serde_json::json!("javascript:alert(1)");
        fs::write(store.state_file(), serde_json::to_vec(&primary).unwrap()).unwrap();

        let restored = store.load_or_create_default().unwrap();
        assert!(restored.library.bookmarks.as_slice().is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn valid_backup_is_loaded_after_primary_state_corruption() {
        let (mut store, root) = test_store();
        let first = store.load_or_create_default().unwrap();
        store.save(&first).unwrap();
        let mut updated = first.clone();
        updated.settings.language = "en".into();
        store.save(&updated).unwrap();
        fs::write(store.state_file(), b"{ broken").unwrap();
        let restored = store.load_or_create_default().unwrap();
        assert_eq!(restored.settings.language, "ru");
        assert_eq!(restored.workspace.groups[0].id, "group_main");
        let _ = fs::remove_dir_all(root);
    }
}
