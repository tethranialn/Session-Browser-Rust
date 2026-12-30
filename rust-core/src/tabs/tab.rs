//! Tab identity, metadata and persistable tab records.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabRef {
    pub id: String,
    pub anonymous: bool,
}

/// One user-visible browser tab in the current workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceTab {
    pub identity: TabRef,
    /// Tabs are restored dormant; an absent URL means no page has been activated yet.
    pub url: Option<String>,
    pub title: String,
    /// Pinned tabs stay at the start of their group.
    pub pinned: bool,
}

/// Persistable tab metadata. Anonymous tabs cannot be represented by this type.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceTabSnapshot {
    pub id: String,
    pub url: Option<String>,
    pub title: String,
    /// Older workspace snapshots omit pinned state and restore tabs as unpinned.
    #[serde(default)]
    pub pinned: bool,
}
