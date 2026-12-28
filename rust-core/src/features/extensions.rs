//! Conservative extension manifest validation. Execution is left to a later
//! sandboxed engine adapter; this module never loads extension code itself.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub entry_point: String,
    #[serde(default)]
    pub requested_permissions: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtensionError {
    InvalidId,
    InvalidEntryPoint,
    UnsupportedPermission,
    TooManyPermissions,
}

const ALLOWED_PERMISSIONS: &[&str] = &["storage", "tabs", "bookmarks", "activeTab"];

impl ExtensionManifest {
    pub fn validate(&self) -> Result<(), ExtensionError> {
        if self.id.is_empty()
            || self.id.len() > 80
            || !self
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(ExtensionError::InvalidId);
        }
        if self.entry_point.is_empty()
            || self.entry_point.starts_with('/')
            || self.entry_point.contains("..")
            || self.entry_point.contains('\\')
            || self.entry_point.contains(':')
        {
            return Err(ExtensionError::InvalidEntryPoint);
        }
        if self.requested_permissions.len() > 16 {
            return Err(ExtensionError::TooManyPermissions);
        }
        if self
            .requested_permissions
            .iter()
            .any(|permission| !ALLOWED_PERMISSIONS.contains(&permission.as_str()))
        {
            return Err(ExtensionError::UnsupportedPermission);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extension_manifest_defaults_to_disabled_and_rejects_broad_permissions() {
        let manifest = ExtensionManifest {
            id: "ext_sample".into(),
            name: "Sample".into(),
            version: "1.0.0".into(),
            entry_point: "index.html".into(),
            requested_permissions: vec!["tabs".into()],
            enabled: false,
        };
        assert_eq!(manifest.validate(), Ok(()));
        let mut hostile = manifest;
        hostile.requested_permissions = vec!["nativeMessaging".into()];
        assert_eq!(
            hostile.validate(),
            Err(ExtensionError::UnsupportedPermission)
        );
        hostile.requested_permissions = vec![];
        hostile.entry_point = "../outside.html".into();
        assert_eq!(hostile.validate(), Err(ExtensionError::InvalidEntryPoint));
    }
}
