//! Backwards-compatible workspace API facade.
pub use crate::tabs::{
    BrowserWorkspace, WorkspaceError, WorkspaceGroup, WorkspaceGroupSnapshot,
    WorkspaceSnapshot, WorkspaceTab, WorkspaceTabSnapshot, WORKSPACE_SNAPSHOT_VERSION,
};
