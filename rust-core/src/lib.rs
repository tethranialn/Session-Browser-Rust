#![forbid(unsafe_code)]

//! Engine-independent domain and persistence rules for {session::browser} [R].
//! CEF adapters are isolated in the application crate.

pub mod accounts;
pub mod backup;
pub mod core;
pub mod data;
pub mod features;
pub mod library;
pub mod navigation;
pub mod permissions;
pub mod sessions;
pub mod tabs;
pub mod workspace;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Isolated,
    NormalBrowser,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabRef {
    pub id: String,
    pub anonymous: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupRef {
    pub id: String,
    pub kind: GroupKind,
    pub tabs: Vec<TabRef>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileIdentity {
    pub partition_name: String,
    pub persistent: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityError {
    InvalidGroupId,
    InvalidTabId,
    TabNotInGroup,
}

impl fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGroupId => formatter.write_str("invalid group identifier"),
            Self::InvalidTabId => formatter.write_str("invalid tab identifier"),
            Self::TabNotInGroup => formatter.write_str("tab does not belong to the supplied group"),
        }
    }
}

impl Error for IdentityError {}

pub(crate) fn has_valid_id_prefix(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    })
}

pub fn profile_for_tab(group: &GroupRef, tab: &TabRef) -> Result<ProfileIdentity, IdentityError> {
    if !has_valid_id_prefix(&group.id, "group_") {
        return Err(IdentityError::InvalidGroupId);
    }
    if !has_valid_id_prefix(&tab.id, "tab_") {
        return Err(IdentityError::InvalidTabId);
    }
    if !group
        .tabs
        .iter()
        .any(|candidate| candidate.id == tab.id && candidate.anonymous == tab.anonymous)
    {
        return Err(IdentityError::TabNotInGroup);
    }

    if tab.anonymous {
        return Ok(ProfileIdentity {
            partition_name: format!("psb_anon_{}", tab.id),
            persistent: false,
        });
    }
    let owner_id = match group.kind {
        GroupKind::Isolated => &tab.id,
        GroupKind::NormalBrowser => &group.id,
    };
    Ok(ProfileIdentity {
        partition_name: format!("psb_{owner_id}"),
        persistent: true,
    })
}

pub fn persistable_tab_ids(tabs: &[TabRef]) -> Vec<&str> {
    tabs.iter()
        .filter(|tab| !tab.anonymous)
        .map(|tab| tab.id.as_str())
        .collect()
}

pub fn persistent_permission_session_keys(
    groups: &[GroupRef],
) -> Result<BTreeSet<String>, IdentityError> {
    let mut keys = BTreeSet::new();
    for group in groups {
        if !has_valid_id_prefix(&group.id, "group_") {
            return Err(IdentityError::InvalidGroupId);
        }
        match group.kind {
            GroupKind::NormalBrowser => {
                keys.insert(format!("psb_{}", group.id));
            }
            GroupKind::Isolated => {
                for tab in group.tabs.iter().filter(|tab| !tab.anonymous) {
                    if !has_valid_id_prefix(&tab.id, "tab_") {
                        return Err(IdentityError::InvalidTabId);
                    }
                    keys.insert(format!("psb_{}", tab.id));
                }
            }
        }
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str, anonymous: bool) -> TabRef {
        TabRef {
            id: id.to_owned(),
            anonymous,
        }
    }
    fn group(id: &str, kind: GroupKind, tabs: Vec<TabRef>) -> GroupRef {
        GroupRef {
            id: id.to_owned(),
            kind,
            tabs,
        }
    }

    #[test]
    fn normal_browser_tabs_share_the_group_profile() {
        let first = tab("tab_first", false);
        let second = tab("tab_second", false);
        let group = group(
            "group_main",
            GroupKind::NormalBrowser,
            vec![first.clone(), second.clone()],
        );
        let first_profile = profile_for_tab(&group, &first).unwrap();
        let second_profile = profile_for_tab(&group, &second).unwrap();
        assert_eq!(first_profile, second_profile);
        assert_eq!(first_profile.partition_name, "psb_group_main");
        assert!(first_profile.persistent);
    }

    #[test]
    fn isolated_tabs_have_distinct_persistent_profiles() {
        let first = tab("tab_first", false);
        let second = tab("tab_second", false);
        let group = group(
            "group_chat",
            GroupKind::Isolated,
            vec![first.clone(), second.clone()],
        );
        assert_eq!(
            profile_for_tab(&group, &first).unwrap().partition_name,
            "psb_tab_first"
        );
        assert_eq!(
            profile_for_tab(&group, &second).unwrap().partition_name,
            "psb_tab_second"
        );
    }

    #[test]
    fn anonymous_tabs_are_unique_ephemeral_profiles_and_are_not_persisted() {
        let private = tab("tab_private", true);
        let regular = tab("tab_regular", false);
        let group = group(
            "group_main",
            GroupKind::NormalBrowser,
            vec![private.clone(), regular.clone()],
        );
        assert_eq!(
            profile_for_tab(&group, &private).unwrap().partition_name,
            "psb_anon_tab_private"
        );
        assert!(!profile_for_tab(&group, &private).unwrap().persistent);
        assert_eq!(
            persistable_tab_ids(&[private, regular]),
            vec!["tab_regular"]
        );
    }

    #[test]
    fn invalid_ids_and_unknown_tabs_are_rejected() {
        let valid_tab = tab("tab_ok", false);
        let valid_group = group("group_ok", GroupKind::Isolated, vec![valid_tab.clone()]);
        assert_eq!(
            profile_for_tab(&valid_group, &tab("tab_../escape", false)),
            Err(IdentityError::InvalidTabId)
        );
        assert_eq!(
            profile_for_tab(
                &group(
                    "group_../escape",
                    GroupKind::Isolated,
                    vec![valid_tab.clone()]
                ),
                &valid_tab
            ),
            Err(IdentityError::InvalidGroupId)
        );
        assert_eq!(
            profile_for_tab(&valid_group, &tab("tab_other", false)),
            Err(IdentityError::TabNotInGroup)
        );
    }

    #[test]
    fn permission_keys_exclude_anonymous_tabs_and_follow_group_scope() {
        let groups = vec![
            group(
                "group_main",
                GroupKind::NormalBrowser,
                vec![tab("tab_one", false), tab("tab_private", true)],
            ),
            group(
                "group_chat",
                GroupKind::Isolated,
                vec![tab("tab_a", false), tab("tab_b", false)],
            ),
        ];
        assert_eq!(
            persistent_permission_session_keys(&groups).unwrap(),
            BTreeSet::from([
                "psb_group_main".into(),
                "psb_tab_a".into(),
                "psb_tab_b".into()
            ])
        );
    }
}
