//! Versioned workspace snapshot schema.
use super::groups::WorkspaceGroupSnapshot;
use serde::{Deserialize, Serialize};

/// Current persisted workspace format. Bump this when its JSON contract changes.
pub const WORKSPACE_SNAPSHOT_VERSION: u32 = 2;
/// Workspace v1 snapshots are still accepted; they did not store pin state.
pub const PREVIOUS_WORKSPACE_SNAPSHOT_VERSION: u32 = 1;

/// Versioned, JSON-compatible workspace state.
///
/// Active selection and anonymous tabs are intentionally absent. Restored tabs
/// are always regular tabs and remain dormant until an explicit user action.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSnapshot {
    pub schema_version: u32,
    pub groups: Vec<WorkspaceGroupSnapshot>,
}
