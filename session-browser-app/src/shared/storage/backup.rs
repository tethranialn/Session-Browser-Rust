//! Encrypted, versioned import/export of workspace and browser metadata.
use session_browser_core::{
    accounts::{Account, AccountStore},
    backup::{
        decrypt_backup, encrypt_backup, BackupError, BackupManifest, BackupPackage,
        BACKUP_SCHEMA_VERSION,
    },
    core::state::PersistedApplicationState,
};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BackupOptions {
    /// Include saved account names/usernames in the export.
    pub include_accounts: bool,
    /// Also include the opaque OS/application-encrypted password payloads.
    /// This must be an explicit opt-in; plaintext passwords are never exported.
    pub include_encrypted_passwords: bool,
}

pub struct BackupService;

impl BackupService {
    /// Export a validated state as an authenticated encrypted backup envelope.
    ///
    /// Profile directories are intentionally excluded in this first import/export
    /// milestone. This avoids copying live SQLite/LevelDB profile files without a
    /// coordinated CEF shutdown and crash-safe directory transaction.
    pub fn export_encrypted(
        state: &PersistedApplicationState,
        password: &str,
        options: BackupOptions,
    ) -> Result<Vec<u8>, BackupError> {
        let mut state = state.clone();
        state
            .validate_and_normalize()
            .map_err(|_| BackupError::InvalidPayload)?;

        let accounts_json = if options.include_accounts {
            let accounts: Vec<Account> = state
                .accounts
                .as_slice()
                .iter()
                .map(|account| account.export_copy(options.include_encrypted_passwords))
                .collect();
            Some(serde_json::to_vec(&accounts).map_err(|_| BackupError::InvalidPayload)?)
        } else {
            None
        };

        // Accounts live in their own optional backup section. Clearing the
        // embedded copy makes the section flag meaningful and avoids ambiguity
        // on restore.
        state.accounts = AccountStore::default();
        let state_json = serde_json::to_vec(&state).map_err(|_| BackupError::InvalidPayload)?;
        let created_at_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64;

        let package = BackupPackage {
            manifest: BackupManifest {
                schema_version: BACKUP_SCHEMA_VERSION,
                created_at_unix_ms,
                includes_profiles: false,
                includes_accounts: options.include_accounts,
            },
            state_json,
            accounts_json,
            profile_files: Vec::new(),
        };
        let package_json = package.to_json()?;
        encrypt_backup(&package_json, password)
    }

    /// Decrypt, authenticate, parse, and validate a backup without mutating disk.
    pub fn import_encrypted(
        envelope: &[u8],
        password: &str,
    ) -> Result<PersistedApplicationState, BackupError> {
        let package_json = decrypt_backup(envelope, password)?;
        let package = BackupPackage::from_json(&package_json)?;

        // This service does not yet replace live CEF profile folders. Refuse a
        // package containing profile files rather than silently ignoring them.
        if package.manifest.includes_profiles || !package.profile_files.is_empty() {
            return Err(BackupError::InvalidPayload);
        }

        let mut state: PersistedApplicationState =
            serde_json::from_slice(&package.state_json).map_err(|_| BackupError::InvalidPayload)?;

        if package.manifest.includes_accounts {
            let accounts = package.accounts_json.ok_or(BackupError::InvalidPayload)?;
            state.accounts =
                serde_json::from_slice(&accounts).map_err(|_| BackupError::InvalidPayload)?;
        } else {
            state.accounts = AccountStore::default();
        }

        state
            .validate_and_normalize()
            .map_err(|_| BackupError::InvalidPayload)?;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use session_browser_core::{
        accounts::Account,
        core::{settings::BrowserSettings, state::APPLICATION_STATE_VERSION},
        library::BrowserLibrary,
        permissions::PermissionStore,
        workspace::BrowserWorkspace,
        GroupKind,
    };

    fn sample_state() -> PersistedApplicationState {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_main", false)
            .unwrap();

        let mut accounts = AccountStore::default();
        let mut account = Account::new("account_personal", "Personal", "user@example.test");
        account.encrypted_password = Some("opaque-encrypted-payload".into());
        account.has_password = true;
        accounts.add(account).unwrap();

        PersistedApplicationState {
            schema_version: APPLICATION_STATE_VERSION,
            workspace: workspace.snapshot_for_persistence(),
            settings: BrowserSettings::default(),
            permissions: PermissionStore::default(),
            accounts,
            library: BrowserLibrary::default(),
        }
    }

    #[test]
    fn encrypted_backup_round_trips_workspace_and_optional_account_metadata() {
        let original = sample_state();
        let envelope = BackupService::export_encrypted(
            &original,
            "a-long-backup-password",
            BackupOptions {
                include_accounts: true,
                include_encrypted_passwords: true,
            },
        )
        .unwrap();

        let restored =
            BackupService::import_encrypted(&envelope, "a-long-backup-password").unwrap();
        assert_eq!(restored.workspace, original.workspace);
        assert_eq!(restored.accounts, original.accounts);
        assert_eq!(restored.settings, original.settings);
    }

    #[test]
    fn account_export_is_redacted_unless_encrypted_payloads_are_explicitly_included() {
        let original = sample_state();
        let envelope = BackupService::export_encrypted(
            &original,
            "a-long-backup-password",
            BackupOptions {
                include_accounts: true,
                include_encrypted_passwords: false,
            },
        )
        .unwrap();

        let restored =
            BackupService::import_encrypted(&envelope, "a-long-backup-password").unwrap();
        let account = &restored.accounts.as_slice()[0];
        assert_eq!(account.username, "user@example.test");
        assert!(account.encrypted_password.is_none());
        assert!(!account.has_password);
    }

    #[test]
    fn backup_without_accounts_does_not_restore_account_records() {
        let original = sample_state();
        let envelope = BackupService::export_encrypted(
            &original,
            "a-long-backup-password",
            BackupOptions::default(),
        )
        .unwrap();

        let restored =
            BackupService::import_encrypted(&envelope, "a-long-backup-password").unwrap();
        assert!(restored.accounts.as_slice().is_empty());
        assert_eq!(restored.workspace, original.workspace);
    }

    #[test]
    fn wrong_password_and_modified_envelope_are_rejected_without_state_mutation() {
        let original = sample_state();
        let mut envelope = BackupService::export_encrypted(
            &original,
            "a-long-backup-password",
            BackupOptions::default(),
        )
        .unwrap();

        assert_eq!(
            BackupService::import_encrypted(&envelope, "incorrect-password"),
            Err(BackupError::InvalidPassword)
        );

        let final_byte = envelope.len() - 1;
        envelope[final_byte] ^= 0x20;
        assert_eq!(
            BackupService::import_encrypted(&envelope, "a-long-backup-password"),
            Err(BackupError::InvalidPassword)
        );
        assert_eq!(original.workspace.groups.len(), 1);
    }

    #[test]
    fn invalid_password_is_rejected_during_export() {
        let error = BackupService::export_encrypted(
            &sample_state(),
            "short",
            BackupOptions::default(),
        )
        .unwrap_err();
        assert_eq!(error, BackupError::InvalidPassword);
    }
}
