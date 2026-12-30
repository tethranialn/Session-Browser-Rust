//! Default-deny site permissions keyed by persistent browser session identity.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum PermissionName {
    #[serde(rename = "media-audio")]
    MediaAudio,
    #[serde(rename = "media-video")]
    MediaVideo,
    #[serde(rename = "display-capture")]
    DisplayCapture,
    Geolocation,
    #[serde(rename = "geolocation-approximate")]
    GeolocationApproximate,
    Notifications,
    #[serde(rename = "clipboard-read")]
    ClipboardRead,
    #[serde(rename = "clipboard-sanitized-write")]
    ClipboardSanitizedWrite,
    Midi,
    #[serde(rename = "midiSysex")]
    MidiSysex,
    #[serde(rename = "pointerLock")]
    PointerLock,
    Fullscreen,
    #[serde(rename = "openExternal")]
    OpenExternal,
    Serial,
    Usb,
    Hid,
    #[serde(rename = "local-fonts")]
    LocalFonts,
    #[serde(rename = "idle-detection")]
    IdleDetection,
    #[serde(rename = "local-network")]
    LocalNetwork,
    #[serde(rename = "loopback-network")]
    LoopbackNetwork,
}

impl PermissionName {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::MediaAudio => "media-audio",
            Self::MediaVideo => "media-video",
            Self::DisplayCapture => "display-capture",
            Self::Geolocation => "geolocation",
            Self::GeolocationApproximate => "geolocation-approximate",
            Self::Notifications => "notifications",
            Self::ClipboardRead => "clipboard-read",
            Self::ClipboardSanitizedWrite => "clipboard-sanitized-write",
            Self::Midi => "midi",
            Self::MidiSysex => "midi-sysex",
            Self::PointerLock => "pointer-lock",
            Self::Fullscreen => "fullscreen",
            Self::OpenExternal => "open-external",
            Self::Serial => "serial",
            Self::Usb => "usb",
            Self::Hid => "hid",
            Self::LocalFonts => "local-fonts",
            Self::IdleDetection => "idle-detection",
            Self::LocalNetwork => "local-network",
            Self::LoopbackNetwork => "loopback-network",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::MediaAudio => "Микрофон",
            Self::MediaVideo => "Камера",
            Self::DisplayCapture => "Захват экрана",
            Self::Geolocation => "Местоположение",
            Self::GeolocationApproximate => "Приблизительное местоположение",
            Self::Notifications => "Уведомления",
            Self::ClipboardRead => "Чтение буфера обмена",
            Self::ClipboardSanitizedWrite => "Запись в буфер обмена",
            Self::Midi => "MIDI-устройства",
            Self::MidiSysex => "MIDI System Exclusive",
            Self::PointerLock => "Блокировка указателя",
            Self::Fullscreen => "Полноэкранный режим",
            Self::OpenExternal => "Открытие внешних приложений",
            Self::Serial => "Последовательные устройства",
            Self::Usb => "USB-устройства",
            Self::Hid => "Устройства HID",
            Self::LocalFonts => "Локальные шрифты",
            Self::IdleDetection => "Определение активности",
            Self::LocalNetwork => "Локальная сеть",
            Self::LoopbackNetwork => "Доступ к loopback-сети",
        }
    }

    pub fn from_slug(value: &str) -> Option<Self> {
        Some(match value {
            "media-audio" => Self::MediaAudio,
            "media-video" => Self::MediaVideo,
            "display-capture" => Self::DisplayCapture,
            "geolocation" => Self::Geolocation,
            "geolocation-approximate" => Self::GeolocationApproximate,
            "notifications" => Self::Notifications,
            "clipboard-read" => Self::ClipboardRead,
            "clipboard-sanitized-write" => Self::ClipboardSanitizedWrite,
            "midi" => Self::Midi,
            "midi-sysex" => Self::MidiSysex,
            "pointer-lock" => Self::PointerLock,
            "fullscreen" => Self::Fullscreen,
            "open-external" => Self::OpenExternal,
            "serial" => Self::Serial,
            "usb" => Self::Usb,
            "hid" => Self::Hid,
            "local-fonts" => Self::LocalFonts,
            "idle-detection" => Self::IdleDetection,
            "local-network" => Self::LocalNetwork,
            "loopback-network" => Self::LoopbackNetwork,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Allow,
    Deny,
}

/// Inherited permission policy for the browser or a workspace group.
/// Missing values mean Ask; the CEF adapter maps Ask to deny until the user
/// has made an explicit site decision.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDefault {
    #[default]
    Ask,
    Allow,
    Deny,
}

impl PermissionDefault {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ask => "Спрашивать (по умолчанию запрещать)",
            Self::Allow => "Разрешать",
            Self::Deny => "Запрещать",
        }
    }

    pub fn from_slug(value: &str) -> Option<Self> {
        match value {
            "ask" => Some(Self::Ask),
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

pub type OriginRules = BTreeMap<PermissionName, PermissionDecision>;
pub type SessionRules = BTreeMap<String, OriginRules>;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PermissionStore(BTreeMap<String, SessionRules>);

impl PermissionStore {
    pub fn set(
        &mut self,
        session_key: &str,
        origin: &str,
        permission: PermissionName,
        decision: PermissionDecision,
    ) -> bool {
        if !valid_session_key(session_key) || canonical_origin(origin).as_deref() != Some(origin) {
            return false;
        }
        self.0
            .entry(session_key.to_owned())
            .or_default()
            .entry(origin.to_owned())
            .or_default()
            .insert(permission, decision);
        true
    }

    pub fn get(
        &self,
        session_key: &str,
        origin: &str,
        permission: PermissionName,
    ) -> Option<PermissionDecision> {
        let origin = canonical_origin(origin)?;
        self.0
            .get(session_key)?
            .get(&origin)?
            .get(&permission)
            .copied()
    }

    /// Missing rules are denied. Callers must never treat absence as permission.
    pub fn is_allowed(&self, session_key: &str, origin: &str, permission: PermissionName) -> bool {
        self.get(session_key, origin, permission) == Some(PermissionDecision::Allow)
    }

    /// Remove every saved permission decision for one origin in one session.
    /// Returns the number of permission decisions removed.
    pub fn remove_origin(&mut self, session_key: &str, origin: &str) -> usize {
        let Some(origin) = canonical_origin(origin) else {
            return 0;
        };
        let Some(sessions) = self.0.get_mut(session_key) else {
            return 0;
        };
        let removed = sessions.remove(&origin).map_or(0, |rules| rules.len());
        let session_is_empty = sessions.is_empty();
        if session_is_empty {
            self.0.remove(session_key);
        }
        removed
    }

    /// Remove one saved decision and prune empty origin/session maps.
    pub fn remove(
        &mut self,
        session_key: &str,
        origin: &str,
        permission: PermissionName,
    ) -> bool {
        let Some(origin) = canonical_origin(origin) else {
            return false;
        };

        let (removed, session_is_empty) = {
            let Some(sessions) = self.0.get_mut(session_key) else {
                return false;
            };
            let Some(rules) = sessions.get_mut(&origin) else {
                return false;
            };
            let removed = rules.remove(&permission).is_some();
            if rules.is_empty() {
                sessions.remove(&origin);
            }
            (removed, sessions.is_empty())
        };

        if session_is_empty {
            self.0.remove(session_key);
        }
        removed
    }

    pub fn retain_valid_sessions(&mut self, valid: &BTreeSet<String>) {
        self.0.retain(|key, _| valid.contains(key));
    }

    pub fn normalize(&mut self, valid_session_keys: &BTreeSet<String>) {
        self.0.retain(|key, origins| {
            if !valid_session_keys.contains(key) || !valid_session_key(key) {
                return false;
            }
            origins.retain(|origin, rules| {
                canonical_origin(origin).as_deref() == Some(origin) && !rules.is_empty()
            });
            !origins.is_empty()
        });
    }

    pub fn session_count(&self) -> usize {
        self.0.len()
    }
    pub fn origin_count(&self) -> usize {
        self.0.values().map(BTreeMap::len).sum()
    }
}

pub fn canonical_origin(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let origin = url.origin().ascii_serialization();
    (origin == value).then_some(origin)
}

fn valid_session_key(value: &str) -> bool {
    ["psb_group_", "psb_tab_"].iter().any(|prefix| {
        value.strip_prefix(prefix).is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_default_slugs_are_stable_and_reject_unknown_values() {
        for value in [
            PermissionDefault::Ask,
            PermissionDefault::Allow,
            PermissionDefault::Deny,
        ] {
            assert_eq!(PermissionDefault::from_slug(value.slug()), Some(value));
        }
        assert_eq!(PermissionDefault::from_slug("grant"), None);
    }

    #[test]
    fn permission_names_have_stable_route_slugs() {
        for permission in [
            PermissionName::MediaAudio,
            PermissionName::MediaVideo,
            PermissionName::Geolocation,
            PermissionName::Notifications,
            PermissionName::ClipboardRead,
            PermissionName::ClipboardSanitizedWrite,
            PermissionName::Midi,
            PermissionName::MidiSysex,
            PermissionName::PointerLock,
            PermissionName::Serial,
            PermissionName::Usb,
            PermissionName::Hid,
            PermissionName::LocalFonts,
            PermissionName::IdleDetection,
            PermissionName::LocalNetwork,
            PermissionName::LoopbackNetwork,
        ] {
            assert_eq!(PermissionName::from_slug(permission.slug()), Some(permission));
        }
        assert_eq!(PermissionName::from_slug("../notifications"), None);
    }

    #[test]
    fn permissions_are_default_deny_and_scoped_to_each_session() {
        let mut permissions = PermissionStore::default();
        assert!(!permissions.is_allowed(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications
        ));
        assert!(permissions.set(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications,
            PermissionDecision::Allow
        ));
        assert!(permissions.is_allowed(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications
        ));
        assert!(!permissions.is_allowed(
            "psb_tab_other",
            "https://example.com",
            PermissionName::Notifications
        ));
    }

    #[test]
    fn remove_deletes_only_one_permission_and_prunes_empty_maps() {
        let mut permissions = PermissionStore::default();
        permissions.set(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications,
            PermissionDecision::Allow,
        );
        permissions.set(
            "psb_group_main",
            "https://example.com",
            PermissionName::Geolocation,
            PermissionDecision::Deny,
        );

        assert!(permissions.remove(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications,
        ));
        assert_eq!(
            permissions.get(
                "psb_group_main",
                "https://example.com",
                PermissionName::Notifications,
            ),
            None
        );
        assert_eq!(
            permissions.get(
                "psb_group_main",
                "https://example.com",
                PermissionName::Geolocation,
            ),
            Some(PermissionDecision::Deny)
        );
        assert!(!permissions.remove(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications,
        ));
        assert!(permissions.remove(
            "psb_group_main",
            "https://example.com",
            PermissionName::Geolocation,
        ));
        assert_eq!(permissions.session_count(), 0);
        assert_eq!(permissions.origin_count(), 0);
    }

    #[test]
    fn remove_origin_clears_all_rules_only_for_the_selected_session() {
        let mut permissions = PermissionStore::default();
        for permission in [PermissionName::Notifications, PermissionName::Geolocation] {
            permissions.set(
                "psb_group_main",
                "https://example.com",
                permission,
                PermissionDecision::Allow,
            );
        }
        permissions.set(
            "psb_group_main",
            "https://other.example",
            PermissionName::Notifications,
            PermissionDecision::Deny,
        );
        permissions.set(
            "psb_group_isolated",
            "https://example.com",
            PermissionName::Notifications,
            PermissionDecision::Deny,
        );

        assert_eq!(permissions.remove_origin("psb_group_main", "https://example.com"), 2);
        assert_eq!(permissions.get(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications
        ), None);
        assert_eq!(permissions.get(
            "psb_group_main",
            "https://other.example",
            PermissionName::Notifications
        ), Some(PermissionDecision::Deny));
        assert_eq!(permissions.get(
            "psb_group_isolated",
            "https://example.com",
            PermissionName::Notifications
        ), Some(PermissionDecision::Deny));
        assert_eq!(permissions.remove_origin("psb_group_main", "https://example.com/path"), 0);
    }

    #[test]
    fn invalid_origins_and_ephemeral_keys_cannot_receive_rules() {
        let mut permissions = PermissionStore::default();
        assert!(!permissions.set(
            "psb_anon_tab_private",
            "https://example.com",
            PermissionName::Geolocation,
            PermissionDecision::Allow
        ));
        assert!(!permissions.set(
            "psb_group_main",
            "https://user:pass@example.com",
            PermissionName::Geolocation,
            PermissionDecision::Allow
        ));
        assert!(!permissions.set(
            "psb_group_main",
            "https://example.com/path",
            PermissionName::Geolocation,
            PermissionDecision::Allow
        ));
    }

    #[test]
    fn normalization_discards_orphan_sessions_and_malformed_origins() {
        let mut permissions = PermissionStore::default();
        permissions.set(
            "psb_group_main",
            "https://example.com",
            PermissionName::Notifications,
            PermissionDecision::Allow,
        );
        permissions.set(
            "psb_group_orphan",
            "https://example.com",
            PermissionName::Notifications,
            PermissionDecision::Allow,
        );
        permissions
            .0
            .entry("psb_group_main".into())
            .or_default()
            .insert("https://example.com/path".into(), OriginRules::new());
        permissions.normalize(&BTreeSet::from(["psb_group_main".to_owned()]));
        assert_eq!(permissions.session_count(), 1);
        assert_eq!(permissions.origin_count(), 1);
    }

    #[test]
    fn canonical_origin_rejects_non_web_schemes_and_noncanonical_paths() {
        assert_eq!(canonical_origin("file:///tmp"), None);
        assert_eq!(
            canonical_origin("https://example.com"),
            Some("https://example.com".into())
        );
        assert_eq!(canonical_origin("https://example.com/"), None);
    }
}
