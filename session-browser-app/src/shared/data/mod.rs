//! Data stores and backup package models used by the app layer.
pub use session_browser_core::{
    accounts::{Account, AccountError, AccountStore},
    backup::{BackupError, BackupManifest, BackupPackage, ProfileFile},
    library::{Bookmark, BookmarkStore, BrowserLibrary, DownloadRecord, DownloadStatus, DownloadStore, HistoryEntry, HistoryStore, LibraryError},
    permissions::{PermissionDecision, PermissionName, PermissionStore},
};
