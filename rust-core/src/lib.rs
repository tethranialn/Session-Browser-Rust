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

pub use sessions::partitions::{
    persistable_tab_ids, persistent_permission_session_keys, profile_for_tab,
    IdentityError, ProfileIdentity,
};
pub(crate) use sessions::partitions::has_valid_id_prefix;
pub use tabs::{GroupKind, GroupRef, TabRef};
