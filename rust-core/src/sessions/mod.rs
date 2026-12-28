//! Browser profiles, cookies, and site permission state.
pub mod cookies;
pub mod partitions;
pub use crate::permissions::{PermissionDecision, PermissionName, PermissionStore};
