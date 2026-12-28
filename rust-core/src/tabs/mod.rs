//! Tab and group domain APIs.
pub mod commands;
pub mod context_menu;
pub mod groups;
pub mod layout;
pub mod snapshot;
pub mod tabs;
pub mod workspace;

pub use groups::{GroupKind, GroupRef, WorkspaceGroup, WorkspaceGroupSnapshot};
pub use snapshot::{WorkspaceSnapshot, WORKSPACE_SNAPSHOT_VERSION};
pub use tabs::{TabRef, WorkspaceTab, WorkspaceTabSnapshot};
pub use workspace::{BrowserWorkspace, WorkspaceError};
