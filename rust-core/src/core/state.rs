//! Versioned persisted application state.
use super::settings::BrowserSettings;
use crate::{
    accounts::AccountStore,
    library::BrowserLibrary,
    permissions::PermissionStore,
    workspace::{BrowserWorkspace, WorkspaceSnapshot},
    GroupKind,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const APPLICATION_STATE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedApplicationState {
    pub schema_version: u32,
    pub workspace: WorkspaceSnapshot,
    #[serde(default)]
    pub settings: BrowserSettings,
    #[serde(default)]
    pub permissions: PermissionStore,
    #[serde(default)]
    pub accounts: AccountStore,
    #[serde(default)]
    pub library: BrowserLibrary,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateValidationError {
    UnsupportedVersion,
    InvalidWorkspace,
    DuplicateOrInvalidAccount,
    InvalidLibrary,
}

impl PersistedApplicationState {
    pub fn validate_and_normalize(&mut self) -> Result<(), StateValidationError> {
        if self.schema_version != APPLICATION_STATE_VERSION {
            return Err(StateValidationError::UnsupportedVersion);
        }
        let workspace = BrowserWorkspace::restore_snapshot(self.workspace.clone())
            .map_err(|_| StateValidationError::InvalidWorkspace)?;
        self.settings.normalize();
        self.accounts
            .normalize()
            .map_err(|_| StateValidationError::DuplicateOrInvalidAccount)?;
        self.library
            .validate_and_normalize()
            .map_err(|_| StateValidationError::InvalidLibrary)?;

        let keys = permission_session_keys(&workspace);
        self.permissions.normalize(&keys);
        Ok(())
    }
}

pub fn permission_session_keys(workspace: &BrowserWorkspace) -> BTreeSet<String> {
    workspace
        .groups()
        .iter()
        .flat_map(|group| match group.kind {
            GroupKind::NormalBrowser => vec![format!("psb_{}", group.id)],
            GroupKind::Isolated => group
                .tabs
                .iter()
                .filter(|tab| !tab.identity.anonymous)
                .map(|tab| format!("psb_{}", tab.identity.id))
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accounts::Account,
        permissions::{PermissionDecision, PermissionName},
        GroupKind,
    };

    #[test]
    fn state_validation_rejects_unknown_schema_and_drops_orphan_permissions() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_one", false)
            .unwrap();
        let mut state = PersistedApplicationState {
            schema_version: APPLICATION_STATE_VERSION,
            workspace: workspace.snapshot_for_persistence(),
            settings: BrowserSettings::default(),
            permissions: PermissionStore::default(),
            accounts: AccountStore::default(),
            library: BrowserLibrary::default(),
        };
        state.permissions.set(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications,
            PermissionDecision::Allow,
        );
        state.permissions.set(
            "psb_group_orphan",
            "https://example.com",
            PermissionName::Notifications,
            PermissionDecision::Allow,
        );
        state.validate_and_normalize().unwrap();
        assert!(state
            .permissions
            .get(
                "psb_group_main",
                "https://example.com",
                PermissionName::Notifications
            )
            .is_some());
        assert!(state
            .permissions
            .get(
                "psb_group_orphan",
                "https://example.com",
                PermissionName::Notifications
            )
            .is_none());

        state.schema_version = 999;
        assert_eq!(
            state.validate_and_normalize(),
            Err(StateValidationError::UnsupportedVersion)
        );
    }

    #[test]
    fn semantically_invalid_library_data_is_rejected() {
        let workspace = BrowserWorkspace::default();
        let mut state = PersistedApplicationState {
            schema_version: APPLICATION_STATE_VERSION,
            workspace: workspace.snapshot_for_persistence(),
            settings: BrowserSettings::default(),
            permissions: PermissionStore::default(),
            accounts: AccountStore::default(),
            library: serde_json::from_value(serde_json::json!({
                "bookmarks": [{
                    "id": "bookmark_bad",
                    "title": "Unsafe",
                    "url": "javascript:alert(1)",
                    "folder": null
                }],
                "history": [],
                "downloads": []
            }))
            .unwrap(),
        };
        assert_eq!(
            state.validate_and_normalize(),
            Err(StateValidationError::InvalidLibrary)
        );
    }

    #[test]
    fn duplicate_account_ids_are_reported_as_invalid_state() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        let accounts: AccountStore = serde_json::from_value(serde_json::json!([
            Account::new("account_one", "Primary", "user@example.test"),
            Account::new("account_one", "Duplicate", "other@example.test")
        ]))
        .unwrap();
        let mut state = PersistedApplicationState {
            schema_version: APPLICATION_STATE_VERSION,
            workspace: workspace.snapshot_for_persistence(),
            settings: BrowserSettings::default(),
            permissions: PermissionStore::default(),
            accounts,
            library: BrowserLibrary::default(),
        };
        assert_eq!(
            state.validate_and_normalize(),
            Err(StateValidationError::DuplicateOrInvalidAccount)
        );
    }
}
