//! Browser profiles, cookies, permission rules, and identity mapping.
pub mod cookies;
pub mod partitions;
pub mod permissions;

pub use partitions::{
    persistable_tab_ids, persistent_permission_session_keys, profile_for_tab, IdentityError,
    ProfileIdentity,
};
pub use permissions::{PermissionDecision, PermissionName, PermissionStore};
