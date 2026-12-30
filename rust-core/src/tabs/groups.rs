//! Session group domain types and snapshots.
use super::tab::{TabRef, WorkspaceTab, WorkspaceTabSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use crate::permissions::{PermissionDefault, PermissionName};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Isolated,
    NormalBrowser,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupRef {
    pub id: String,
    pub kind: GroupKind,
    pub tabs: Vec<TabRef>,
}

/// One tab group. Isolated groups must have a configured domain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceGroup {
    pub id: String,
    pub kind: GroupKind,
    pub name: String,
    pub color: Option<String>,
    pub domain: Option<String>,
    pub permission_defaults: BTreeMap<PermissionName, PermissionDefault>,
    pub tabs: Vec<WorkspaceTab>,
}

/// Persistable group information, with no transient CEF objects or profile paths.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceGroupSnapshot {
    pub id: String,
    pub kind: GroupKind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    pub domain: Option<String>,
    #[serde(default)]
    pub permission_defaults: BTreeMap<PermissionName, PermissionDefault>,
    pub tabs: Vec<WorkspaceTabSnapshot>,
}
