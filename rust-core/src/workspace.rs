//! In-memory browser workspace state, independent of CEF.
//!
//! The workspace owns group/tab lifecycle and resolves each tab to the
//! product's established profile-isolation contract. Persistence and CEF
//! request-context creation are deliberately handled by later adapters.

use crate::{
    has_valid_id_prefix, navigation::{
        GroupNavigationPolicy, NavigationError, ParsedNavigationTarget, validate_navigation,
    },
    profile_for_tab, GroupKind, GroupRef, IdentityError, ProfileIdentity, TabRef,
};
use std::fmt;

/// One user-visible browser tab in the current workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceTab {
    pub identity: TabRef,
    /// Tabs are restored dormant; an absent URL means no page has been activated yet.
    pub url: Option<String>,
    pub title: String,
}

/// One tab group. Isolated groups must have a configured domain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceGroup {
    pub id: String,
    pub kind: GroupKind,
    pub domain: Option<String>,
    pub tabs: Vec<WorkspaceTab>,
}

/// Current in-memory workspace. It does not write state to disk.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BrowserWorkspace {
    groups: Vec<WorkspaceGroup>,
    active_tab_id: Option<String>,
}

/// Errors returned by browser workspace operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceError {
    Identity(IdentityError),
    GroupAlreadyExists,
    TabAlreadyExists,
    GroupNotFound,
    TabNotFound,
    GroupNotEmpty,
    MissingIsolatedDomain,
    InvalidIsolatedDomain,
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(error) => error.fmt(formatter),
            Self::GroupAlreadyExists => formatter.write_str("group identifier already exists"),
            Self::TabAlreadyExists => formatter.write_str("tab identifier already exists"),
            Self::GroupNotFound => formatter.write_str("group was not found"),
            Self::TabNotFound => formatter.write_str("tab was not found"),
            Self::GroupNotEmpty => formatter.write_str("group still contains tabs"),
            Self::MissingIsolatedDomain => {
                formatter.write_str("isolated groups require a configured domain")
            }
            Self::InvalidIsolatedDomain => {
                formatter.write_str("isolated group domain is invalid")
            }
        }
    }
}

impl std::error::Error for WorkspaceError {}

impl From<IdentityError> for WorkspaceError {
    fn from(error: IdentityError) -> Self {
        Self::Identity(error)
    }
}

impl From<NavigationError> for WorkspaceError {
    fn from(_: NavigationError) -> Self {
        Self::InvalidIsolatedDomain
    }
}

impl BrowserWorkspace {
    /// Add a group. CEF request contexts are created lazily by the engine adapter.
    pub fn create_group(
        &mut self,
        id: impl Into<String>,
        kind: GroupKind,
        domain: Option<String>,
    ) -> Result<(), WorkspaceError> {
        let id = id.into();
        if !has_valid_id_prefix(&id, "group_") {
            return Err(IdentityError::InvalidGroupId.into());
        }
        if self.groups.iter().any(|group| group.id == id) {
            return Err(WorkspaceError::GroupAlreadyExists);
        }

        match kind {
            GroupKind::Isolated => {
                let domain = domain
                    .as_deref()
                    .filter(|value| !value.is_empty())
                    .ok_or(WorkspaceError::MissingIsolatedDomain)?;
                let policy = GroupNavigationPolicy {
                    kind,
                    domain: domain.to_owned(),
                };
                let parsed_domain = ParsedNavigationTarget {
                    scheme: "https",
                    hostname: domain,
                    has_username: false,
                    has_password: false,
                    is_about_blank: false,
                };
                validate_navigation(&policy, &parsed_domain)?;
            }
            GroupKind::NormalBrowser => {}
        }

        self.groups.push(WorkspaceGroup {
            id,
            kind,
            domain,
            tabs: Vec::new(),
        });
        Ok(())
    }

    /// Create a dormant tab in an existing group.
    ///
    /// The first tab becomes active automatically. No URL is loaded and no
    /// profile directory is touched until the engine adapter activates it.
    pub fn create_tab(
        &mut self,
        group_id: &str,
        tab_id: impl Into<String>,
        anonymous: bool,
    ) -> Result<(), WorkspaceError> {
        let tab_id = tab_id.into();
        if !has_valid_id_prefix(&tab_id, "tab_") {
            return Err(IdentityError::InvalidTabId.into());
        }
        if self.find_tab(&tab_id).is_some() {
            return Err(WorkspaceError::TabAlreadyExists);
        }

        let group = self
            .groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .ok_or(WorkspaceError::GroupNotFound)?;

        group.tabs.push(WorkspaceTab {
            identity: TabRef {
                id: tab_id.clone(),
                anonymous,
            },
            url: None,
            title: "New tab".to_owned(),
        });

        if self.active_tab_id.is_none() {
            self.active_tab_id = Some(tab_id);
        }
        Ok(())
    }

    /// Select an existing tab.
    pub fn select_tab(&mut self, tab_id: &str) -> Result<(), WorkspaceError> {
        if self.find_tab(tab_id).is_none() {
            return Err(WorkspaceError::TabNotFound);
        }
        self.active_tab_id = Some(tab_id.to_owned());
        Ok(())
    }

    /// Close a tab. When the active tab is closed, select the tab at the same
    /// position in its group, otherwise the previous last tab, then the first
    /// available tab in the workspace.
    pub fn close_tab(&mut self, tab_id: &str) -> Result<WorkspaceTab, WorkspaceError> {
        let group_index = self
            .groups
            .iter()
            .position(|group| group.tabs.iter().any(|tab| tab.identity.id == tab_id))
            .ok_or(WorkspaceError::TabNotFound)?;
        let tab_index = self.groups[group_index]
            .tabs
            .iter()
            .position(|tab| tab.identity.id == tab_id)
            .ok_or(WorkspaceError::TabNotFound)?;

        let removed = self.groups[group_index].tabs.remove(tab_index);
        if self.active_tab_id.as_deref() == Some(tab_id) {
            self.active_tab_id = self.groups[group_index]
                .tabs
                .get(tab_index.min(self.groups[group_index].tabs.len().saturating_sub(1)))
                .map(|tab| tab.identity.id.clone())
                .or_else(|| {
                    self.groups
                        .iter()
                        .flat_map(|group| group.tabs.iter())
                        .next()
                        .map(|tab| tab.identity.id.clone())
                });
        }

        Ok(removed)
    }

    /// Remove an empty group. Tabs must be closed explicitly first.
    pub fn close_group(&mut self, group_id: &str) -> Result<WorkspaceGroup, WorkspaceError> {
        let index = self
            .groups
            .iter()
            .position(|group| group.id == group_id)
            .ok_or(WorkspaceError::GroupNotFound)?;
        if !self.groups[index].tabs.is_empty() {
            return Err(WorkspaceError::GroupNotEmpty);
        }
        Ok(self.groups.remove(index))
    }

    /// Look up a tab by its stable identifier.
    pub fn tab(&self, tab_id: &str) -> Option<&WorkspaceTab> {
        self.find_tab(tab_id).map(|(_, tab)| tab)
    }

    /// Look up a group by its stable identifier.
    pub fn group(&self, group_id: &str) -> Option<&WorkspaceGroup> {
        self.groups.iter().find(|group| group.id == group_id)
    }

    /// Read all groups in their current display order.
    pub fn groups(&self) -> &[WorkspaceGroup] {
        &self.groups
    }

    /// Identifier of the active tab, if any.
    pub fn active_tab_id(&self) -> Option<&str> {
        self.active_tab_id.as_deref()
    }

    /// Resolve the browser profile that must be used for a tab.
    pub fn profile_for_tab(&self, tab_id: &str) -> Result<ProfileIdentity, WorkspaceError> {
        let (group, tab) = self.find_tab(tab_id).ok_or(WorkspaceError::TabNotFound)?;
        let group_ref = GroupRef {
            id: group.id.clone(),
            kind: group.kind,
            tabs: group
                .tabs
                .iter()
                .map(|tab| tab.identity.clone())
                .collect(),
        };
        Ok(profile_for_tab(&group_ref, &tab.identity)?)
    }

    /// Navigation policy for a tab, derived from its containing group.
    pub fn navigation_policy(
        &self,
        tab_id: &str,
    ) -> Result<GroupNavigationPolicy, WorkspaceError> {
        let (group, _) = self.find_tab(tab_id).ok_or(WorkspaceError::TabNotFound)?;
        Ok(GroupNavigationPolicy {
            kind: group.kind,
            domain: group.domain.clone().unwrap_or_default(),
        })
    }

    /// IDs that may be persisted. Anonymous tab IDs are excluded.
    pub fn persistable_tab_ids(&self) -> Vec<&str> {
        self.groups
            .iter()
            .flat_map(|group| group.tabs.iter())
            .filter(|tab| !tab.identity.anonymous)
            .map(|tab| tab.identity.id.as_str())
            .collect()
    }

    fn find_tab(&self, tab_id: &str) -> Option<(&WorkspaceGroup, &WorkspaceTab)> {
        self.groups.iter().find_map(|group| {
            group
                .tabs
                .iter()
                .find(|tab| tab.identity.id == tab_id)
                .map(|tab| (group, tab))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_reject_invalid_ids_duplicates_and_missing_isolated_domains() {
        let mut workspace = BrowserWorkspace::default();

        assert_eq!(
            workspace.create_group("bad-group", GroupKind::NormalBrowser, None),
            Err(WorkspaceError::Identity(IdentityError::InvalidGroupId))
        );
        assert_eq!(
            workspace.create_group("group_isolated", GroupKind::Isolated, None),
            Err(WorkspaceError::MissingIsolatedDomain)
        );

        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        assert_eq!(
            workspace.create_group("group_main", GroupKind::NormalBrowser, None),
            Err(WorkspaceError::GroupAlreadyExists)
        );
    }

    #[test]
    fn isolated_groups_reject_invalid_domains() {
        let mut workspace = BrowserWorkspace::default();
        assert_eq!(
            workspace.create_group(
                "group_isolated",
                GroupKind::Isolated,
                Some("not a domain".to_owned())
            ),
            Err(WorkspaceError::InvalidIsolatedDomain)
        );
    }

    #[test]
    fn first_created_tab_becomes_active_and_tabs_start_dormant() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_one", false)
            .unwrap();

        let tab = workspace.tab("tab_one").unwrap();
        assert_eq!(tab.url, None);
        assert_eq!(tab.title, "New tab");
        assert_eq!(workspace.active_tab_id(), Some("tab_one"));
    }

    #[test]
    fn tabs_must_have_valid_unique_ids_and_an_existing_group() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();

        assert_eq!(
            workspace.create_tab("group_missing", "tab_one", false),
            Err(WorkspaceError::GroupNotFound)
        );
        assert_eq!(
            workspace.create_tab("group_main", "bad-tab", false),
            Err(WorkspaceError::Identity(IdentityError::InvalidTabId))
        );

        workspace
            .create_tab("group_main", "tab_one", false)
            .unwrap();
        assert_eq!(
            workspace.create_tab("group_main", "tab_one", false),
            Err(WorkspaceError::TabAlreadyExists)
        );
    }

    #[test]
    fn normal_browser_tabs_share_one_profile() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_one", false)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_two", false)
            .unwrap();

        assert_eq!(
            workspace.profile_for_tab("tab_one").unwrap(),
            workspace.profile_for_tab("tab_two").unwrap()
        );
    }

    #[test]
    fn isolated_tabs_have_distinct_profiles_and_domain_policies() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group(
                "group_chat",
                GroupKind::Isolated,
                Some("chat.example".to_owned()),
            )
            .unwrap();
        workspace
            .create_tab("group_chat", "tab_one", false)
            .unwrap();
        workspace
            .create_tab("group_chat", "tab_two", false)
            .unwrap();

        assert_ne!(
            workspace.profile_for_tab("tab_one").unwrap(),
            workspace.profile_for_tab("tab_two").unwrap()
        );
        assert_eq!(
            workspace.navigation_policy("tab_one").unwrap().domain,
            "chat.example"
        );
    }

    #[test]
    fn anonymous_tabs_are_ephemeral_and_never_listed_for_persistence() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_regular", false)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_private", true)
            .unwrap();

        assert!(!workspace.profile_for_tab("tab_private").unwrap().persistent);
        assert_eq!(workspace.persistable_tab_ids(), vec!["tab_regular"]);
    }

    #[test]
    fn closing_the_active_tab_selects_a_neighbor_and_closing_a_group_requires_empty() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_one", false)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_two", false)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_three", false)
            .unwrap();
        workspace.select_tab("tab_two").unwrap();

        assert_eq!(
            workspace.close_group("group_main"),
            Err(WorkspaceError::GroupNotEmpty)
        );
        workspace.close_tab("tab_two").unwrap();
        assert_eq!(workspace.active_tab_id(), Some("tab_three"));
        workspace.close_tab("tab_three").unwrap();
        assert_eq!(workspace.active_tab_id(), Some("tab_one"));
        workspace.close_tab("tab_one").unwrap();
        assert_eq!(workspace.active_tab_id(), None);
        workspace.close_group("group_main").unwrap();
        assert!(workspace.groups().is_empty());
    }
}
