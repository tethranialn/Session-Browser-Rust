//! Tab and group state API.
pub mod commands;
pub mod layout;
pub use crate::workspace::{
    BrowserWorkspace, WorkspaceError, WorkspaceGroup, WorkspaceSnapshot, WorkspaceTab,
    WorkspaceGroupSnapshot, WorkspaceTabSnapshot, WORKSPACE_SNAPSHOT_VERSION,
};
