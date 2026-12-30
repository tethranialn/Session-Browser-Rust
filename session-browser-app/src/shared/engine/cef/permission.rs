use cef::*;
use session_browser_core::permissions::{
    canonical_origin, PermissionDecision, PermissionDefault, PermissionName,
};
use std::sync::{Arc, Mutex};

#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MessageBoxW,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PermissionPolicy {
    Allow,
    Deny,
    Ask,
}

/// A denied request always wins; otherwise an unresolved Ask must stay Ask.
fn combine_permission_policies(
    policies: impl IntoIterator<Item = PermissionPolicy>,
) -> PermissionPolicy {
    let mut saw_policy = false;
    let mut saw_ask = false;
    for policy in policies {
        saw_policy = true;
        match policy {
            PermissionPolicy::Deny => return PermissionPolicy::Deny,
            PermissionPolicy::Ask => saw_ask = true,
            PermissionPolicy::Allow => {}
        }
    }
    if !saw_policy || saw_ask {
        PermissionPolicy::Ask
    } else {
        PermissionPolicy::Allow
    }
}

fn ask_permission_once(origin: &str, permissions: &[PermissionName]) -> bool {
    let labels = permissions
        .iter()
        .map(|permission| permission.label())
        .collect::<Vec<_>>()
        .join(", ");
    let message = format!(
        "Сайт {origin} запрашивает доступ: {labels}.\n\nРазрешить только для этого запроса?\n\nДля постоянного решения используйте настройки разрешений сайта (Ctrl+Shift+P), группы или браузера."
    );
    let title = "Запрос разрешения — {session::browser} [R]";
    #[cfg(target_os = "windows")]
    {
        let message = message.encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>();
        let title = title.encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            ) == IDYES
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (message, title);
        false
    }
}

use crate::shared::sessions::SessionContext;

wrap_permission_handler! {
    pub(super) struct SessionPermissionHandler {
        session_context: Arc<Mutex<Option<SessionContext>>>,
        tab_id: String,
    }

    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> i32 {
            let audio = MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE.get_raw() as u32;
            let video = MediaAccessPermissionTypes::DEVICE_VIDEO_CAPTURE.get_raw() as u32;
            let supported = audio | video;
            let required = if requested_permissions == 0
                || requested_permissions & !supported != 0
            {
                None
            } else {
                let mut required = Vec::new();
                if requested_permissions & audio != 0 {
                    required.push(PermissionName::MediaAudio);
                }
                if requested_permissions & video != 0 {
                    required.push(PermissionName::MediaVideo);
                }
                Some(required)
            };

            let allowed = required.is_some_and(|required| {
                self.resolve_policy(requesting_origin, &required) == PermissionPolicy::Allow
                    || (self.resolve_policy(requesting_origin, &required) == PermissionPolicy::Ask
                        && Self::requesting_origin(requesting_origin)
                            .is_some_and(|origin| ask_permission_once(&origin, &required)))
            });

            if let Some(callback) = callback {
                if allowed {
                    callback.cont(requested_permissions);
                } else {
                    callback.cancel();
                }
            }
            1
        }

        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            let required = Self::prompt_permissions(requested_permissions);
            let result = if let Some(required) = required {
                match self.resolve_policy(requesting_origin, &required) {
                    PermissionPolicy::Allow => PermissionRequestResult::ACCEPT,
                    PermissionPolicy::Deny => PermissionRequestResult::DENY,
                    PermissionPolicy::Ask => Self::requesting_origin(requesting_origin)
                        .is_some_and(|origin| ask_permission_once(&origin, &required))
                        .then_some(PermissionRequestResult::ACCEPT)
                        .unwrap_or(PermissionRequestResult::DENY),
                }
            } else {
                PermissionRequestResult::DENY
            };

            if let Some(callback) = callback {
                callback.cont(result);
            }
            1
        }
    }
}

impl SessionPermissionHandler {
    fn requesting_origin(value: Option<&CefString>) -> Option<String> {
        let value = value.map(ToString::to_string)?;
        canonical_origin(&value).filter(|origin| origin == &value)
    }

    fn resolve_policy(
        &self,
        requesting_origin: Option<&CefString>,
        required: &[PermissionName],
    ) -> PermissionPolicy {
        let Some(origin) = Self::requesting_origin(requesting_origin) else {
            return PermissionPolicy::Deny;
        };
        if required.is_empty() {
            return PermissionPolicy::Deny;
        }
        let Ok(context) = self.session_context.lock() else {
            return PermissionPolicy::Deny;
        };
        let Some(context) = context.as_ref() else {
            return PermissionPolicy::Deny;
        };
        // Private/anonymous tabs never inherit persistent permission grants.
        if context.is_anonymous_tab(&self.tab_id) {
            return PermissionPolicy::Deny;
        }

        combine_permission_policies(required.iter().map(|permission| {
            match context.site_permission(&self.tab_id, &origin, *permission) {
                Some(PermissionDecision::Allow) => PermissionPolicy::Allow,
                Some(PermissionDecision::Deny) => PermissionPolicy::Deny,
                None => match context.permission_default(&self.tab_id, *permission) {
                    PermissionDefault::Allow => PermissionPolicy::Allow,
                    PermissionDefault::Deny => PermissionPolicy::Deny,
                    PermissionDefault::Ask => PermissionPolicy::Ask,
                },
            }
        }))
    }

    fn prompt_permissions(requested: u32) -> Option<Vec<PermissionName>> {
        let flags = [
            (PermissionRequestTypes::CAMERA_STREAM.get_raw() as u32, &[PermissionName::MediaVideo][..]),
            (PermissionRequestTypes::CAMERA_PAN_TILT_ZOOM.get_raw() as u32, &[PermissionName::MediaVideo][..]),
            (PermissionRequestTypes::MIC_STREAM.get_raw() as u32, &[PermissionName::MediaAudio][..]),
            (PermissionRequestTypes::GEOLOCATION.get_raw() as u32, &[PermissionName::Geolocation][..]),
            (PermissionRequestTypes::NOTIFICATIONS.get_raw() as u32, &[PermissionName::Notifications][..]),
            (PermissionRequestTypes::CLIPBOARD.get_raw() as u32, &[PermissionName::ClipboardRead][..]),
            (PermissionRequestTypes::LOCAL_FONTS.get_raw() as u32, &[PermissionName::LocalFonts][..]),
            (PermissionRequestTypes::IDLE_DETECTION.get_raw() as u32, &[PermissionName::IdleDetection][..]),
            (PermissionRequestTypes::MIDI_SYSEX.get_raw() as u32, &[PermissionName::Midi, PermissionName::MidiSysex][..]),
            (PermissionRequestTypes::POINTER_LOCK.get_raw() as u32, &[PermissionName::PointerLock][..]),
            (PermissionRequestTypes::LOCAL_NETWORK.get_raw() as u32, &[PermissionName::LocalNetwork][..]),
            (PermissionRequestTypes::LOCAL_NETWORK_ACCESS_DEPRECATED.get_raw() as u32, &[PermissionName::LocalNetwork][..]),
            (PermissionRequestTypes::LOOPBACK_NETWORK.get_raw() as u32, &[PermissionName::LoopbackNetwork][..]),
        ];
        let supported = flags.iter().fold(0, |mask, (flag, _)| mask | *flag);
        if requested == 0 || requested & !supported != 0 {
            return None;
        }

        let mut required = Vec::new();
        for (flag, permissions) in flags {
            if requested & flag != 0 {
                required.extend_from_slice(permissions);
            }
        }
        (!required.is_empty()).then_some(required)
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_policy_is_deny_first_and_asks_when_any_permission_is_unresolved() {
        assert_eq!(
            combine_permission_policies([PermissionPolicy::Allow, PermissionPolicy::Allow]),
            PermissionPolicy::Allow
        );
        assert_eq!(
            combine_permission_policies([PermissionPolicy::Allow, PermissionPolicy::Ask]),
            PermissionPolicy::Ask
        );
        assert_eq!(
            combine_permission_policies([PermissionPolicy::Ask, PermissionPolicy::Deny]),
            PermissionPolicy::Deny
        );
        assert_eq!(
            combine_permission_policies(std::iter::empty()),
            PermissionPolicy::Ask
        );
    }

    #[test]
    fn permission_prompt_parser_rejects_unknown_or_empty_request_masks() {
        assert_eq!(SessionPermissionHandler::prompt_permissions(0), None);
        assert_eq!(SessionPermissionHandler::prompt_permissions(u32::MAX), None);
        assert!(SessionPermissionHandler::prompt_permissions(
            PermissionRequestTypes::NOTIFICATIONS.get_raw() as u32
        )
        .is_some_and(|permissions| permissions == [PermissionName::Notifications]));
    }
}
