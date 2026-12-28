#![forbid(unsafe_code)]

//! Engine-independent session identity rules for the Session Browser migration.
//!
//! This crate intentionally does not depend on CEF or Electron. It captures the
//! existing product's profile-isolation contract so it can be tested before a
//! browser engine is integrated.

pub mod navigation;
pub mod workspace;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

/// The two group modes currently supported by Session Browser.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    /// Each regular tab receives a separate persistent browser profile.
    Isolated,
    /// All regular tabs in the group share one persistent browser profile.
    NormalBrowser,
}

/// The identity and persistence flag needed to locate one tab's browser profile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabRef {
    pub id: String,
    pub anonymous: bool,
}

/// The part of a group required to resolve profile identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupRef {
    pub id: String,
    pub kind: GroupKind,
    pub tabs: Vec<TabRef>,
}

/// Logical profile identity, independent of Electron's or CEF's on-disk layout.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileIdentity {
    /// Stable logical partition name, e.g. `psb_tab_...` or `psb_group_...`.
    pub partition_name: String,
    /// Anonymous profiles are ephemeral and must not be persisted.
    pub persistent: bool,
}

/// Invalid or inconsistent identity data.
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

/// Resolve the logical browser profile for a tab using the existing product rules.
///
/// Anonymous tabs always get a unique ephemeral profile. Otherwise, a tab in an
/// isolated group gets a tab-scoped profile, while a tab in a normal-browser
/// group shares the group's persistent profile.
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

/// Return the regular tabs that are allowed into the persisted application state.
///
/// Anonymous tabs are deliberately omitted; callers must not serialize their
/// URL or session identity as a saved tab.
pub fn persistable_tab_ids(tabs: &[TabRef]) -> Vec<&str> {
    tabs.iter()
        .filter(|tab| !tab.anonymous)
        .map(|tab| tab.id.as_str())
        .collect()
}

/// Return the partition keys for which permission rules may be persisted.
///
/// Normal-browser groups keep one group-scoped key. Isolated groups keep one key
/// per regular tab. Anonymous tabs never contribute a persisted permission key.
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

        let first_profile = profile_for_tab(&group, &first).unwrap();
        let second_profile = profile_for_tab(&group, &second).unwrap();

        assert_eq!(first_profile.partition_name, "psb_tab_first");
        assert_eq!(second_profile.partition_name, "psb_tab_second");
        assert_ne!(first_profile, second_profile);
        assert!(first_profile.persistent && second_profile.persistent);
    }

    #[test]
    fn anonymous_tabs_are_unique_ephemeral_profiles_in_any_group_kind() {
        let anonymous = tab("tab_private", true);
        let regular = tab("tab_regular", false);
        let group = group(
            "group_main",
            GroupKind::NormalBrowser,
            vec![anonymous.clone(), regular.clone()],
        );

        let private_profile = profile_for_tab(&group, &anonymous).unwrap();
        let regular_profile = profile_for_tab(&group, &regular).unwrap();

        assert_eq!(private_profile.partition_name, "psb_anon_tab_private");
        assert!(!private_profile.persistent);
        assert_eq!(regular_profile.partition_name, "psb_group_main");
        assert_ne!(private_profile, regular_profile);
    }

    #[test]
    fn anonymous_tabs_are_excluded_from_persisted_tab_ids() {
        let tabs = vec![
            tab("tab_one", false),
            tab("tab_private", true),
            tab("tab_two", false),
        ];

        assert_eq!(persistable_tab_ids(&tabs), vec!["tab_one", "tab_two"]);
    }

    #[test]
    fn permission_keys_follow_group_and_tab_scope() {
        let groups = vec![
            group(
                "group_main",
                GroupKind::NormalBrowser,
                vec![tab("tab_a", false), tab("tab_private", true)],
            ),
            group(
                "group_chat",
                GroupKind::Isolated,
                vec![
                    tab("tab_b", false),
                    tab("tab_c", false),
                    tab("tab_secret", true),
                ],
            ),
        ];

        let keys = persistent_permission_session_keys(&groups).unwrap();

        assert_eq!(
            keys,
            BTreeSet::from([
                "psb_group_main".to_owned(),
                "psb_tab_b".to_owned(),
                "psb_tab_c".to_owned(),
            ])
        );
    }

    #[test]
    fn invalid_ids_and_tabs_from_another_group_are_rejected() {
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
}
