//! User data models, account metadata, and backup primitives.
pub mod accounts;
pub mod backup;
pub mod bookmarks;
pub mod downloads;
pub mod history;
pub mod password_vault;
pub mod library;
mod validation;

pub use accounts::{Account, AccountError, AccountStore, MAX_ACCOUNTS, MAX_ACCOUNT_TEXT};
pub use backup::{
    BackupError, BackupManifest, BackupPackage, ProfileFile, BACKUP_SCHEMA_VERSION,
    MAX_BACKUP_BYTES, MAX_PROFILE_FILE_BYTES,
};
pub use bookmarks::{Bookmark, BookmarkStore};
pub use downloads::{DownloadRecord, DownloadStatus, DownloadStore};
pub use history::{HistoryEntry, HistoryStore};
pub use password_vault::{
    ImportedCredential, PasswordVault, PasswordVaultEntrySummary, PasswordVaultEnvelope,
    PasswordVaultError, PasswordVaultPassword, VaultImportReport, MAX_PASSWORD_VAULT_BYTES,
};
pub use library::{BrowserLibrary, LibraryError, LibrarySuggestion};
