//! Encrypted, separately persisted password vault with idle auto-lock.
use session_browser_core::data::{
    ImportedCredential, PasswordVault, PasswordVaultEntrySummary, PasswordVaultEnvelope,
    PasswordVaultError, PasswordVaultPassword, VaultImportReport, MAX_PASSWORD_VAULT_BYTES,
};
use std::{
    error::Error,
    fs,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    thread,
    time::{Duration, Instant},
};

const AUTO_LOCK_AFTER: Duration = Duration::from_secs(10 * 60);
const AUTO_LOCK_POLL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PasswordVaultStatus {
    pub configured: bool,
    pub unlocked: bool,
    /// Count is withheld while locked so the UI does not disclose vault metadata.
    pub count: Option<usize>,
    pub auto_lock_minutes: u8,
}

struct VaultRuntime {
    vault: Option<PasswordVault>,
    last_activity: Option<Instant>,
}

/// Application-facing vault service. It writes only the encrypted envelope;
/// decrypted credentials and the derived key remain in process memory.
#[derive(Clone)]
pub struct PasswordVaultStore {
    file: PathBuf,
    runtime: Arc<Mutex<VaultRuntime>>,
}

impl PasswordVaultStore {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        let runtime = Arc::new(Mutex::new(VaultRuntime {
            vault: None,
            last_activity: None,
        }));
        start_auto_lock_worker(Arc::downgrade(&runtime));
        Self {
            file: file.into(),
            runtime,
        }
    }

    pub fn file_path(&self) -> &Path {
        &self.file
    }

    pub fn status(&self) -> PasswordVaultStatus {
        let mut runtime = self.runtime.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        expire_if_idle(&mut runtime);
        PasswordVaultStatus {
            configured: self.file.is_file(),
            unlocked: runtime.vault.is_some(),
            count: runtime.vault.as_ref().map(|vault| vault.entries().len()),
            auto_lock_minutes: (AUTO_LOCK_AFTER.as_secs() / 60) as u8,
        }
    }

    /// Create a new vault file and leave it unlocked in this process.
    /// Existing vault files are never silently overwritten.
    pub fn setup(&self, master_password: &str) -> Result<PasswordVaultStatus, Box<dyn Error>> {
        if self.file.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "password vault is already configured",
            ).into());
        }
        let vault = PasswordVault::create(master_password)?;
        persist_envelope(&self.file, &vault)?;
        let mut runtime = self.lock_runtime()?;
        runtime.vault = Some(vault);
        runtime.last_activity = Some(Instant::now());
        drop(runtime);
        Ok(self.status())
    }

    /// Unlock by authenticating and decrypting the on-disk AES-GCM envelope.
    pub fn unlock(&self, master_password: &str) -> Result<PasswordVaultStatus, Box<dyn Error>> {
        let bytes = fs::read(&self.file)?;
        if bytes.is_empty() || bytes.len() > MAX_PASSWORD_VAULT_BYTES {
            return Err(PasswordVaultError::CorruptEnvelope.into());
        }
        let envelope: PasswordVaultEnvelope = serde_json::from_slice(&bytes)
            .map_err(|_| PasswordVaultError::CorruptEnvelope)?;
        let vault = PasswordVault::unlock(master_password, &envelope)?;
        let mut runtime = self.lock_runtime()?;
        runtime.vault = Some(vault);
        runtime.last_activity = Some(Instant::now());
        drop(runtime);
        Ok(self.status())
    }

    /// Explicitly lock and zeroize the in-memory key and credential buffers.
    pub fn lock(&self) -> PasswordVaultStatus {
        let mut runtime = self.runtime.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        runtime.vault.take();
        runtime.last_activity = None;
        drop(runtime);
        self.status()
    }

    pub fn entries(&self) -> Result<Vec<PasswordVaultEntrySummary>, Box<dyn Error>> {
        let mut runtime = self.lock_runtime()?;
        touch_unlocked(&mut runtime)?;
        let entries = runtime
            .vault
            .as_ref()
            .expect("touch_unlocked guarantees an open vault")
            .entries();
        Ok(entries)
    }

    pub fn reveal_password(&self, id: &str) -> Result<PasswordVaultPassword, Box<dyn Error>> {
        let mut runtime = self.lock_runtime()?;
        touch_unlocked(&mut runtime)?;
        let password = runtime
            .vault
            .as_ref()
            .expect("touch_unlocked guarantees an open vault")
            .password(id)?;
        Ok(password)
    }

    pub fn save_credential(
        &self,
        id: Option<&str>,
        origin: &str,
        title: &str,
        username: &str,
        password: Option<&str>,
    ) -> Result<String, Box<dyn Error>> {
        self.mutate_and_persist(|vault| {
            vault.upsert(id, origin, title, username, password)
        })
    }

    pub fn delete_credential(&self, id: &str) -> Result<(), Box<dyn Error>> {
        self.mutate_and_persist(|vault| vault.delete(id))
    }

    pub fn import_csv(&self, csv: &str) -> Result<VaultImportReport, Box<dyn Error>> {
        self.mutate_and_persist(|vault| vault.import_csv(csv))
    }

    pub fn change_master_password(
        &self,
        new_master_password: &str,
    ) -> Result<(), Box<dyn Error>> {
        self.mutate_and_persist(|vault| vault.change_master_password(new_master_password))
    }

    fn mutate_and_persist<T>(
        &self,
        operation: impl FnOnce(&mut PasswordVault) -> Result<T, PasswordVaultError>,
    ) -> Result<T, Box<dyn Error>> {
        let mut runtime = self.lock_runtime()?;
        touch_unlocked(&mut runtime)?;
        let vault = runtime
            .vault
            .as_mut()
            .expect("touch_unlocked guarantees an open vault");
        let value = operation(vault)?;
        // Persist a fresh randomized nonce on every mutation. The file remains
        // ciphertext-only; no account or password value enters the main state file.
        persist_envelope(&self.file, vault)?;
        runtime.last_activity = Some(Instant::now());
        Ok(value)
    }

    fn lock_runtime(&self) -> io::Result<std::sync::MutexGuard<'_, VaultRuntime>> {
        self.runtime
            .lock()
            .map_err(|_| io::Error::other("password vault state is unavailable"))
    }
}

fn persist_envelope(file: &Path, vault: &PasswordVault) -> Result<(), Box<dyn Error>> {
    let envelope = vault.envelope()?;
    let bytes = serde_json::to_vec(&envelope)?;
    if bytes.len() > MAX_PASSWORD_VAULT_BYTES {
        return Err(PasswordVaultError::PayloadTooLarge.into());
    }
    session_browser_core::core::persistence::atomic_write_bytes(file, &bytes)?;
    Ok(())
}

fn touch_unlocked(runtime: &mut VaultRuntime) -> Result<(), PasswordVaultError> {
    expire_if_idle(runtime);
    if runtime.vault.is_none() {
        return Err(PasswordVaultError::VaultLocked);
    }
    runtime.last_activity = Some(Instant::now());
    Ok(())
}

fn expire_if_idle(runtime: &mut VaultRuntime) {
    if runtime
        .last_activity
        .is_some_and(|last_activity| last_activity.elapsed() >= AUTO_LOCK_AFTER)
    {
        runtime.vault.take();
        runtime.last_activity = None;
    }
}

fn start_auto_lock_worker(runtime: Weak<Mutex<VaultRuntime>>) {
    let _ = thread::Builder::new()
        .name("session-browser-vault-auto-lock".to_owned())
        .spawn(move || loop {
            thread::sleep(AUTO_LOCK_POLL);
            let Some(runtime) = runtime.upgrade() else {
                break;
            };
            let Ok(mut state) = runtime.lock() else {
                break;
            };
            expire_if_idle(&mut state);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEST_VAULT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn temp_file() -> (PathBuf, PathBuf) {
        let sequence = TEST_VAULT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "session-browser-vault-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        (directory.join("password-vault.json"), directory)
    }

    #[test]
    fn encrypted_vault_survives_lock_restart_and_unlock_without_plaintext_on_disk() {
        let (file, directory) = temp_file();
        let store = PasswordVaultStore::new(&file);
        let status = store.setup("a-long-master-password").unwrap();
        assert!(status.configured && status.unlocked);
        store
            .save_credential(
                None,
                "https://example.com/login",
                "Example",
                "alice",
                Some("not-in-plaintext"),
            )
            .unwrap();
        let bytes = fs::read(&file).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("not-in-plaintext"));
        assert!(!String::from_utf8_lossy(&bytes).contains("alice"));

        store.lock();
        assert_eq!(store.entries().err().unwrap().to_string(), PasswordVaultError::VaultLocked.to_string());
        assert_eq!(store.unlock("incorrect-password").err().unwrap().to_string(), PasswordVaultError::WrongPasswordOrCorruptData.to_string());

        let reopened = PasswordVaultStore::new(&file);
        assert!(reopened.unlock("a-long-master-password").unwrap().unlocked);
        let entries = reopened.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].origin, "https://example.com");
        assert_eq!(reopened.reveal_password(&entries[0].id).unwrap().expose(), "not-in-plaintext");
        drop(reopened);
        drop(store);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn credential_updates_delete_and_master_password_rotation_persist() {
        let (file, directory) = temp_file();
        let store = PasswordVaultStore::new(&file);
        store.setup("old-master-password").unwrap();
        let id = store
            .save_credential(None, "example.com", "Example", "alice", Some("secret"))
            .unwrap();
        store
            .save_credential(Some(&id), "example.com/account", "Work", "alice", None)
            .unwrap();
        assert_eq!(store.entries().unwrap()[0].title, "Work");
        store.change_master_password("new-master-password").unwrap();
        store.lock();
        assert!(store.unlock("old-master-password").is_err());
        assert!(store.unlock("new-master-password").is_ok());
        store.delete_credential(&id).unwrap();
        assert!(store.entries().unwrap().is_empty());
        drop(store);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn csv_import_updates_matching_origin_and_username() {
        let (file, directory) = temp_file();
        let store = PasswordVaultStore::new(&file);
        store.setup("a-long-master-password").unwrap();
        let report = store
            .import_csv("name,url,username,password\nExample,https://example.com,alice,secret\n")
            .unwrap();
        assert_eq!(report.added, 1);
        let updated = store
            .import_csv("name,url,username,password\nWork,https://example.com/path,alice,new-secret\n")
            .unwrap();
        assert_eq!(updated.updated, 1);
        assert_eq!(
            store.reveal_password(&store.entries().unwrap()[0].id).unwrap().expose(),
            "new-secret"
        );
        drop(store);
        let _ = fs::remove_dir_all(directory);
    }
}
