//! In-memory browser workspace lifecycle, independent of CEF.
use crate::{
    has_valid_id_prefix,
    navigation::{
        validate_navigation, GroupNavigationPolicy, NavigationError, ParsedNavigationTarget,
    },
    profile_for_tab,
    tabs::{
        groups::{GroupKind, GroupRef, WorkspaceGroup, WorkspaceGroupSnapshot},
        snapshot::{WorkspaceSnapshot, PREVIOUS_WORKSPACE_SNAPSHOT_VERSION, WORKSPACE_SNAPSHOT_VERSION},
        tab::{TabRef, WorkspaceTab, WorkspaceTabSnapshot},
    },
    permissions::{PermissionDefault, PermissionName},
    IdentityError, ProfileIdentity,
};
use std::{
    collections::{HashMap, HashSet},
    fmt,
};
use url::Url;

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
    UnsupportedSnapshotVersion,
    InvalidTabUrl,
    InvalidTabOrder,
    InvalidGroupName,
    InvalidGroupColor,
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
            Self::InvalidIsolatedDomain => formatter.write_str("isolated group domain is invalid"),
            Self::UnsupportedSnapshotVersion => {
                formatter.write_str("workspace snapshot version is not supported")
            }
            Self::InvalidTabUrl => {
                formatter.write_str("persisted tab URL violates the browser navigation policy")
            }
            Self::InvalidTabOrder => {
                formatter.write_str("tab order must contain every tab in the group exactly once")
            }
            Self::InvalidGroupName => {
                formatter.write_str("group names must contain 1 to 64 visible characters")
            }
            Self::InvalidGroupColor => {
                formatter.write_str("group color must be a six-digit hexadecimal RGB value")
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

        let name = if id == "group_main" {
            "Основная".to_owned()
        } else if kind == GroupKind::Isolated {
            format!("Изолированная — {}", domain.as_deref().unwrap_or("сессия"))
        } else {
            "Новая группа".to_owned()
        };
        self.groups.push(WorkspaceGroup {
            id,
            kind,
            name,
            color: None,
            domain,
            permission_defaults: Default::default(),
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
            pinned: false,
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

    /// Pin or unpin a tab. Pinned tabs move before unpinned tabs, while the
    /// order inside each section remains stable.
    pub fn set_tab_pinned(&mut self, tab_id: &str, pinned: bool) -> Result<(), WorkspaceError> {
        let group = self
            .groups
            .iter_mut()
            .find(|group| group.tabs.iter().any(|tab| tab.identity.id == tab_id))
            .ok_or(WorkspaceError::TabNotFound)?;
        let tab = group
            .tabs
            .iter_mut()
            .find(|tab| tab.identity.id == tab_id)
            .ok_or(WorkspaceError::TabNotFound)?;
        tab.pinned = pinned;
        group.tabs.sort_by_key(|tab| !tab.pinned);
        Ok(())
    }

    /// Reorder every tab in a group without changing the active selection.
    ///
    /// The new order must be a complete permutation of the group's current tab
    /// IDs. Requiring a full permutation prevents a stale drag-and-drop view
    /// from silently dropping tabs or duplicating entries.
    pub fn reorder_tabs(
        &mut self,
        group_id: &str,
        ordered_tab_ids: &[String],
    ) -> Result<(), WorkspaceError> {
        let group = self
            .groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .ok_or(WorkspaceError::GroupNotFound)?;

        let current_ids: HashSet<&str> = group
            .tabs
            .iter()
            .map(|tab| tab.identity.id.as_str())
            .collect();
        let requested_ids: HashSet<&str> =
            ordered_tab_ids.iter().map(String::as_str).collect();
        if ordered_tab_ids.len() != group.tabs.len()
            || requested_ids.len() != ordered_tab_ids.len()
            || requested_ids != current_ids
        {
            return Err(WorkspaceError::InvalidTabOrder);
        }

        let pinned_prefix = ordered_tab_ids
            .iter()
            .map(|id| {
                group
                    .tabs
                    .iter()
                    .find(|tab| tab.identity.id == *id)
                    .is_some_and(|tab| tab.pinned)
            })
            .collect::<Vec<_>>();
        let mut saw_unpinned = false;
        for is_pinned in pinned_prefix {
            if !is_pinned {
                saw_unpinned = true;
            } else if saw_unpinned {
                return Err(WorkspaceError::InvalidTabOrder);
            }
        }

        let positions: HashMap<&str, usize> = ordered_tab_ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), index))
            .collect();
        group
            .tabs
            .sort_by_key(|tab| positions[tab.identity.id.as_str()]);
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

    /// Rename a group after validating user-supplied text.
    pub fn rename_group(&mut self, group_id: &str, name: &str) -> Result<(), WorkspaceError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(WorkspaceError::InvalidGroupName);
        }
        let group = self.groups.iter_mut()
            .find(|group| group.id == group_id)
            .ok_or(WorkspaceError::GroupNotFound)?;
        group.name = name.to_owned();
        Ok(())
    }

    /// Set a six-digit RGB color or clear the current group color.
    pub fn set_group_color(
        &mut self,
        group_id: &str,
        color: Option<&str>,
    ) -> Result<(), WorkspaceError> {
        let normalized = match color.map(str::trim).filter(|value| !value.is_empty()) {
            None => None,
            Some(value) => {
                let digits = value.strip_prefix('#').unwrap_or(value);
                if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err(WorkspaceError::InvalidGroupColor);
                }
                Some(format!("#{digits}").to_ascii_lowercase())
            }
        };
        let group = self.groups.iter_mut()
            .find(|group| group.id == group_id)
            .ok_or(WorkspaceError::GroupNotFound)?;
        group.color = normalized;
        Ok(())
    }

    /// Look up a tab by its stable identifier.
    pub fn tab(&self, tab_id: &str) -> Option<&WorkspaceTab> {
        self.find_tab(tab_id).map(|(_, tab)| tab)
    }

    /// Look up a group by its stable identifier.
    pub fn group(&self, group_id: &str) -> Option<&WorkspaceGroup> {
        self.groups.iter().find(|group| group.id == group_id)
    }

    /// Read one group-level permission fallback. Ask is represented by absence.
    pub fn group_permission_default(
        &self,
        group_id: &str,
        permission: PermissionName,
    ) -> Option<PermissionDefault> {
        self.group(group_id)?
            .permission_defaults
            .get(&permission)
            .copied()
    }

    /// Set or clear one group-level permission fallback.
    pub fn set_group_permission_default(
        &mut self,
        group_id: &str,
        permission: PermissionName,
        value: PermissionDefault,
    ) -> Result<(), WorkspaceError> {
        let group = self
            .groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .ok_or(WorkspaceError::GroupNotFound)?;
        if value == PermissionDefault::Ask {
            group.permission_defaults.remove(&permission);
        } else {
            group.permission_defaults.insert(permission, value);
        }
        Ok(())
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
            tabs: group.tabs.iter().map(|tab| tab.identity.clone()).collect(),
        };
        Ok(profile_for_tab(&group_ref, &tab.identity)?)
    }

    /// Navigation policy for a tab, derived from its containing group.
    pub fn navigation_policy(&self, tab_id: &str) -> Result<GroupNavigationPolicy, WorkspaceError> {
        let (group, _) = self.find_tab(tab_id).ok_or(WorkspaceError::TabNotFound)?;
        Ok(GroupNavigationPolicy {
            kind: group.kind,
            domain: group.domain.clone().unwrap_or_default(),
        })
    }

    /// Update the address and title known for a tab.
    ///
    /// The URL is metadata only; the engine adapter must still pass it through
    /// the normal navigation policy before loading it.
    pub fn update_tab_navigation(
        &mut self,
        tab_id: &str,
        url: Option<String>,
        title: impl Into<String>,
    ) -> Result<(), WorkspaceError> {
        let (group, _) = self.find_tab(tab_id).ok_or(WorkspaceError::TabNotFound)?;

        if let Some(value) = url.as_deref() {
            let parsed = Url::parse(value).map_err(|_| WorkspaceError::InvalidTabUrl)?;
            let policy = GroupNavigationPolicy {
                kind: group.kind,
                domain: group.domain.clone().unwrap_or_default(),
            };
            let target = ParsedNavigationTarget {
                scheme: parsed.scheme(),
                hostname: parsed.host_str().unwrap_or_default(),
                has_username: !parsed.username().is_empty(),
                has_password: parsed.password().is_some(),
                is_about_blank: value == "about:blank",
            };
            validate_navigation(&policy, &target).map_err(|_| WorkspaceError::InvalidTabUrl)?;
        }

        let tab = self
            .find_tab_mut(tab_id)
            .ok_or(WorkspaceError::TabNotFound)?;
        tab.url = url;
        tab.title = title.into();
        Ok(())
    }

    /// Update only a tab's display title while preserving its last web URL.
    pub fn update_tab_title(
        &mut self,
        tab_id: &str,
        title: impl Into<String>,
    ) -> Result<(), WorkspaceError> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or(WorkspaceError::TabNotFound)?;
        tab.title = title.into();
        Ok(())
    }

    /// Build a persistable snapshot, excluding anonymous tabs and active selection.
    pub fn snapshot_for_persistence(&self) -> WorkspaceSnapshot {
        WorkspaceSnapshot {
            schema_version: WORKSPACE_SNAPSHOT_VERSION,
            groups: self
                .groups
                .iter()
                .map(|group| WorkspaceGroupSnapshot {
                    id: group.id.clone(),
                    kind: group.kind,
                    name: group.name.clone(),
                    color: group.color.clone(),
                    domain: group.domain.clone(),
                    permission_defaults: group.permission_defaults.clone(),
                    tabs: group
                        .tabs
                        .iter()
                        .filter(|tab| !tab.identity.anonymous)
                        .map(|tab| WorkspaceTabSnapshot {
                            id: tab.identity.id.clone(),
                            url: tab.url.clone(),
                            title: tab.title.clone(),
                            pinned: tab.pinned,
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    /// Restore a versioned snapshot. Every restored tab is regular and dormant.
    ///
    /// Group IDs, tab IDs and isolated-group domains are validated by the same
    /// constructors used for live workspace operations. No profile directories
    /// or CEF contexts are created by this method.
    pub fn restore_snapshot(snapshot: WorkspaceSnapshot) -> Result<Self, WorkspaceError> {
        if !matches!(
            snapshot.schema_version,
            PREVIOUS_WORKSPACE_SNAPSHOT_VERSION | WORKSPACE_SNAPSHOT_VERSION
        ) {
            return Err(WorkspaceError::UnsupportedSnapshotVersion);
        }

        let mut workspace = Self::default();
        for group in snapshot.groups {
            let group_id = group.id;
            let name = group.name;
            let color = group.color;
            let permission_defaults = group.permission_defaults;
            workspace.create_group(group_id.clone(), group.kind, group.domain)?;
            if let Some(restored_group) = workspace
                .groups
                .iter_mut()
                .find(|candidate| candidate.id == group_id)
            {
                restored_group.permission_defaults = permission_defaults
                    .into_iter()
                    .filter(|(_, value)| *value != PermissionDefault::Ask)
                    .collect();
            }
            if !name.trim().is_empty() {
                workspace.rename_group(&group_id, &name)?;
            }
            workspace.set_group_color(&group_id, color.as_deref())?;

            for tab in group.tabs {
                let tab_id = tab.id;
                workspace.create_tab(&group_id, tab_id.clone(), false)?;
                workspace.update_tab_navigation(&tab_id, tab.url, tab.title)?;
                workspace.set_tab_pinned(&tab_id, tab.pinned)?;
            }
        }

        // Startup deliberately does not activate a saved tab.
        workspace.active_tab_id = None;
        Ok(workspace)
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

    fn find_tab_mut(&mut self, tab_id: &str) -> Option<&mut WorkspaceTab> {
        self.groups
            .iter_mut()
            .find_map(|group| group.tabs.iter_mut().find(|tab| tab.identity.id == tab_id))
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
    fn group_name_and_color_are_validated_and_persisted() {
        let mut workspace = BrowserWorkspace::default();
        workspace.create_group("group_main", GroupKind::NormalBrowser, None).unwrap();
        workspace.rename_group("group_main", "  Личное  ").unwrap();
        workspace.set_group_color("group_main", Some("#5DBB9B")).unwrap();
        assert_eq!(workspace.group("group_main").unwrap().name, "Личное");
        assert_eq!(workspace.group("group_main").unwrap().color.as_deref(), Some("#5dbb9b"));
        assert_eq!(workspace.rename_group("group_main", " "), Err(WorkspaceError::InvalidGroupName));
        assert_eq!(workspace.set_group_color("group_main", Some("red")), Err(WorkspaceError::InvalidGroupColor));

        let restored = BrowserWorkspace::restore_snapshot(workspace.snapshot_for_persistence()).unwrap();
        assert_eq!(restored.group("group_main").unwrap().name, "Личное");
        assert_eq!(restored.group("group_main").unwrap().color.as_deref(), Some("#5dbb9b"));

        let legacy_json = r#"{"schema_version":1,"groups":[{"id":"group_main","kind":"normal_browser","domain":null,"tabs":[]}]}"#;
        let legacy: WorkspaceSnapshot = serde_json::from_str(legacy_json).unwrap();
        let migrated = BrowserWorkspace::restore_snapshot(legacy).unwrap();
        assert_eq!(migrated.group("group_main").unwrap().name, "Основная");
        assert_eq!(migrated.group("group_main").unwrap().color, None);
    }

    #[test]
    fn group_permission_defaults_survive_snapshot_restore_and_ask_clears_override() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .set_group_permission_default(
                "group_main",
                PermissionName::Notifications,
                PermissionDefault::Allow,
            )
            .unwrap();
        assert_eq!(
            workspace.group_permission_default("group_main", PermissionName::Notifications),
            Some(PermissionDefault::Allow)
        );

        let snapshot = workspace.snapshot_for_persistence();
        let restored = BrowserWorkspace::restore_snapshot(snapshot).unwrap();
        assert_eq!(
            restored.group_permission_default("group_main", PermissionName::Notifications),
            Some(PermissionDefault::Allow)
        );

        workspace
            .set_group_permission_default(
                "group_main",
                PermissionName::Notifications,
                PermissionDefault::Ask,
            )
            .unwrap();
        assert_eq!(
            workspace.group_permission_default("group_main", PermissionName::Notifications),
            None
        );
    }

    #[test]
    fn reordering_tabs_persists_the_requested_order_and_keeps_selection() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        for id in ["tab_one", "tab_two", "tab_three"] {
            workspace.create_tab("group_main", id, false).unwrap();
        }
        workspace.select_tab("tab_two").unwrap();

        workspace
            .reorder_tabs(
                "group_main",
                &["tab_three", "tab_one", "tab_two"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )
            .unwrap();

        let ordered = workspace.groups()[0]
            .tabs
            .iter()
            .map(|tab| tab.identity.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ordered, ["tab_three", "tab_one", "tab_two"]);
        assert_eq!(workspace.active_tab_id(), Some("tab_two"));
        let snapshot = workspace.snapshot_for_persistence();
        let saved_order = snapshot.groups[0]
            .tabs
            .iter()
            .map(|tab| tab.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(saved_order, ["tab_three", "tab_one", "tab_two"]);
        let restored = BrowserWorkspace::restore_snapshot(snapshot).unwrap();
        assert_eq!(
            restored.groups()[0]
                .tabs
                .iter()
                .map(|tab| tab.identity.id.as_str())
                .collect::<Vec<_>>(),
            ["tab_three", "tab_one", "tab_two"]
        );
    }

    #[test]
    fn reorder_rejects_moving_an_unpinned_tab_before_pinned_tabs() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace.create_tab("group_main", "tab_pinned", false).unwrap();
        workspace.create_tab("group_main", "tab_regular", false).unwrap();
        workspace.set_tab_pinned("tab_pinned", true).unwrap();

        assert_eq!(
            workspace.reorder_tabs(
                "group_main",
                &["tab_regular".to_owned(), "tab_pinned".to_owned()]
            ),
            Err(WorkspaceError::InvalidTabOrder)
        );
        assert_eq!(
            workspace.groups()[0]
                .tabs
                .iter()
                .map(|tab| tab.identity.id.as_str())
                .collect::<Vec<_>>(),
            ["tab_pinned", "tab_regular"]
        );
    }

    #[test]
    fn invalid_tab_reorders_are_rejected_without_mutating_the_group() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace.create_tab("group_main", "tab_one", false).unwrap();
        workspace.create_tab("group_main", "tab_two", false).unwrap();

        let duplicate = vec!["tab_one".to_owned(), "tab_one".to_owned()];
        assert_eq!(
            workspace.reorder_tabs("group_main", &duplicate),
            Err(WorkspaceError::InvalidTabOrder)
        );
        let missing = vec!["tab_one".to_owned()];
        assert_eq!(
            workspace.reorder_tabs("group_main", &missing),
            Err(WorkspaceError::InvalidTabOrder)
        );
        let foreign = vec!["tab_one".to_owned(), "tab_foreign".to_owned()];
        assert_eq!(
            workspace.reorder_tabs("group_main", &foreign),
            Err(WorkspaceError::InvalidTabOrder)
        );
        assert_eq!(
            workspace
                .groups()[0]
                .tabs
                .iter()
                .map(|tab| tab.identity.id.as_str())
                .collect::<Vec<_>>(),
            ["tab_one", "tab_two"]
        );
    }

    #[test]
    fn pinned_tabs_move_to_group_front_and_round_trip() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        for id in ["tab_one", "tab_two", "tab_three", "tab_four"] {
            workspace.create_tab("group_main", id, false).unwrap();
        }
        workspace.select_tab("tab_three").unwrap();
        workspace.set_tab_pinned("tab_three", true).unwrap();
        workspace.set_tab_pinned("tab_four", true).unwrap();
        workspace.set_tab_pinned("tab_three", false).unwrap();

        let order = workspace.groups()[0]
            .tabs
            .iter()
            .map(|tab| (tab.identity.id.as_str(), tab.pinned))
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                ("tab_four", true),
                ("tab_three", false),
                ("tab_one", false),
                ("tab_two", false)
            ]
        );
        assert_eq!(workspace.active_tab_id(), Some("tab_three"));

        let snapshot = workspace.snapshot_for_persistence();
        assert_eq!(snapshot.schema_version, WORKSPACE_SNAPSHOT_VERSION);
        assert!(snapshot.groups[0].tabs[0].pinned);
        let restored = BrowserWorkspace::restore_snapshot(snapshot).unwrap();
        assert_eq!(
            restored.groups()[0]
                .tabs
                .iter()
                .map(|tab| (tab.identity.id.as_str(), tab.pinned))
                .collect::<Vec<_>>(),
            order
        );
    }

    #[test]
    fn version_one_snapshots_restore_legacy_tabs_as_unpinned() {
        let snapshot: WorkspaceSnapshot = serde_json::from_str(
            r#"{
                "schema_version": 1,
                "groups": [{
                    "id": "group_main",
                    "kind": "normal_browser",
                    "domain": null,
                    "tabs": [{
                        "id": "tab_one",
                        "url": "https://example.com/",
                        "title": "Example"
                    }]
                }]
            }"#,
        )
        .unwrap();
        let restored = BrowserWorkspace::restore_snapshot(snapshot).unwrap();
        assert!(!restored.tab("tab_one").unwrap().pinned);
        assert_eq!(
            restored.snapshot_for_persistence().schema_version,
            WORKSPACE_SNAPSHOT_VERSION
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
    fn title_only_updates_preserve_the_last_saved_web_address() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_one", false)
            .unwrap();
        workspace
            .update_tab_navigation(
                "tab_one",
                Some("https://example.com/account".to_owned()),
                "Account",
            )
            .unwrap();
        workspace
            .update_tab_title("tab_one", "Signed-in account")
            .unwrap();

        let tab = workspace.tab("tab_one").unwrap();
        assert_eq!(tab.url.as_deref(), Some("https://example.com/account"));
        assert_eq!(tab.title, "Signed-in account");
    }

    #[test]
    fn snapshots_round_trip_regular_tabs_but_never_anonymous_tabs_or_active_selection() {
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
        workspace
            .update_tab_navigation(
                "tab_regular",
                Some("https://example.com/account".to_owned()),
                "Example account",
            )
            .unwrap();
        workspace
            .update_tab_navigation(
                "tab_private",
                Some("https://private.example/secret".to_owned()),
                "Private page",
            )
            .unwrap();

        workspace
            .create_group(
                "group_isolated",
                GroupKind::Isolated,
                Some("chat.example".to_owned()),
            )
            .unwrap();
        workspace
            .create_tab("group_isolated", "tab_chat", false)
            .unwrap();
        workspace
            .update_tab_navigation("tab_chat", Some("https://chat.example/".to_owned()), "Chat")
            .unwrap();

        let snapshot = workspace.snapshot_for_persistence();
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(!json.contains("tab_private"));
        assert!(!json.contains("private.example"));
        assert!(!json.contains("Private page"));
        assert!(!json.contains("active_tab_id"));

        let decoded: WorkspaceSnapshot = serde_json::from_str(&json).unwrap();
        let restored = BrowserWorkspace::restore_snapshot(decoded).unwrap();

        assert_eq!(restored.active_tab_id(), None);
        assert!(restored.tab("tab_private").is_none());
        assert_eq!(
            restored.tab("tab_regular").unwrap().url.as_deref(),
            Some("https://example.com/account")
        );
        assert_eq!(
            restored.tab("tab_regular").unwrap().title,
            "Example account"
        );
        assert_eq!(
            restored.navigation_policy("tab_chat").unwrap().domain,
            "chat.example"
        );
        assert_eq!(
            restored.profile_for_tab("tab_chat").unwrap().partition_name,
            "psb_tab_chat"
        );
    }

    #[test]
    fn snapshot_restore_rejects_unsupported_versions_and_invalid_group_data() {
        let unsupported = WorkspaceSnapshot {
            schema_version: WORKSPACE_SNAPSHOT_VERSION + 1,
            groups: Vec::new(),
        };
        assert_eq!(
            BrowserWorkspace::restore_snapshot(unsupported),
            Err(WorkspaceError::UnsupportedSnapshotVersion)
        );

        let invalid_domain = WorkspaceSnapshot {
            schema_version: WORKSPACE_SNAPSHOT_VERSION,
            groups: vec![WorkspaceGroupSnapshot {
                id: "group_locked".to_owned(),
                kind: GroupKind::Isolated,
                name: String::new(),
                color: None,
                domain: Some("not a valid domain".to_owned()),
                permission_defaults: Default::default(),
                tabs: Vec::new(),
            }],
        };
        assert_eq!(
            BrowserWorkspace::restore_snapshot(invalid_domain),
            Err(WorkspaceError::InvalidIsolatedDomain)
        );
    }

    #[test]
    fn snapshot_json_rejects_unknown_fields_instead_of_silently_accepting_them() {
        let json = r#"{"schema_version":1,"groups":[],"active_tab_id":"tab_unexpected"}"#;
        assert!(serde_json::from_str::<WorkspaceSnapshot>(json).is_err());
    }

    #[test]
    fn tab_navigation_rejects_unsafe_urls_and_out_of_scope_isolated_urls() {
        let mut workspace = BrowserWorkspace::default();
        workspace
            .create_group("group_main", GroupKind::NormalBrowser, None)
            .unwrap();
        workspace
            .create_tab("group_main", "tab_regular", false)
            .unwrap();

        assert_eq!(
            workspace.update_tab_navigation(
                "tab_regular",
                Some("javascript:alert(1)".to_owned()),
                "Unsafe",
            ),
            Err(WorkspaceError::InvalidTabUrl)
        );
        assert_eq!(
            workspace.update_tab_navigation(
                "tab_regular",
                Some("https://user:password@example.com/".to_owned()),
                "Credentials",
            ),
            Err(WorkspaceError::InvalidTabUrl)
        );
        assert_eq!(workspace.tab("tab_regular").unwrap().url, None);

        workspace
            .create_group(
                "group_chat",
                GroupKind::Isolated,
                Some("chat.example".to_owned()),
            )
            .unwrap();
        workspace
            .create_tab("group_chat", "tab_chat", false)
            .unwrap();
        assert_eq!(
            workspace.update_tab_navigation(
                "tab_chat",
                Some("https://example.com/".to_owned()),
                "Outside",
            ),
            Err(WorkspaceError::InvalidTabUrl)
        );
        workspace
            .update_tab_navigation(
                "tab_chat",
                Some("https://login.chat.example/".to_owned()),
                "Login",
            )
            .unwrap();
    }

    #[test]
    fn snapshot_restore_rejects_unsafe_or_out_of_scope_saved_urls() {
        let unsafe_snapshot = WorkspaceSnapshot {
            schema_version: WORKSPACE_SNAPSHOT_VERSION,
            groups: vec![WorkspaceGroupSnapshot {
                id: "group_main".to_owned(),
                kind: GroupKind::NormalBrowser,
                name: String::new(),
                color: None,
                domain: None,
                permission_defaults: Default::default(),
                tabs: vec![WorkspaceTabSnapshot {
                    id: "tab_unsafe".to_owned(),
                    url: Some("javascript:alert(1)".to_owned()),
                    title: "Unsafe".to_owned(),
                    pinned: false,
                }],
            }],
        };
        assert_eq!(
            BrowserWorkspace::restore_snapshot(unsafe_snapshot),
            Err(WorkspaceError::InvalidTabUrl)
        );

        let isolated_snapshot = WorkspaceSnapshot {
            schema_version: WORKSPACE_SNAPSHOT_VERSION,
            groups: vec![WorkspaceGroupSnapshot {
                id: "group_chat".to_owned(),
                kind: GroupKind::Isolated,
                name: String::new(),
                color: None,
                domain: Some("chat.example".to_owned()),
                permission_defaults: Default::default(),
                tabs: vec![WorkspaceTabSnapshot {
                    id: "tab_chat".to_owned(),
                    url: Some("https://attacker.example/".to_owned()),
                    title: "Outside".to_owned(),
                    pinned: false,
                }],
            }],
        };
        assert_eq!(
            BrowserWorkspace::restore_snapshot(isolated_snapshot),
            Err(WorkspaceError::InvalidTabUrl)
        );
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
