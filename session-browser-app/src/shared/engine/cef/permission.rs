use cef::*;
use session_browser_core::permissions::{
    canonical_origin, PermissionDecision, PermissionName,
};
use std::sync::{Arc, Mutex};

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

            // Desktop capture permissions are deliberately excluded. Granting a
            // desktop-video bit without a selected source can expose the whole screen.
            let allowed = requested_permissions != 0
                && requested_permissions & !supported == 0
                && self.request_permissions_allowed(
                    requesting_origin,
                    requested_permissions,
                    audio,
                    video,
                );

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
            let allowed = self.prompt_permissions_allowed(requesting_origin, requested_permissions);
            if let Some(callback) = callback {
                callback.cont(if allowed {
                    PermissionRequestResult::ACCEPT
                } else {
                    PermissionRequestResult::DENY
                });
            }
            1
        }
    }
}

impl SessionPermissionHandler {
    fn requesting_origin(value: Option<&CefString>) -> Option<String> {
        let value = value.map(|value| CefString::from(value).to_string())?;
        canonical_origin(&value).filter(|origin| origin == &value)
    }

    fn all_permissions_allowed(
        &self,
        origin: Option<&CefString>,
        required: &[PermissionName],
    ) -> bool {
        let Some(origin) = Self::requesting_origin(origin) else {
            return false;
        };
        if required.is_empty() {
            return false;
        }
        let Ok(context) = self.session_context.lock() else {
            return false;
        };
        let Some(context) = context.as_ref() else {
            return false;
        };
        if context.is_anonymous_tab(&self.tab_id) {
            return false;
        }
        required.iter().all(|permission| {
            context.site_permission(&self.tab_id, &origin, *permission)
                == Some(PermissionDecision::Allow)
        })
    }

    fn request_permissions_allowed(
        &self,
        origin: Option<&CefString>,
        requested: u32,
        audio: u32,
        video: u32,
    ) -> bool {
        let mut required = Vec::new();
        if requested & audio != 0 {
            required.push(PermissionName::MediaAudio);
        }
        if requested & video != 0 {
            required.push(PermissionName::MediaVideo);
        }
        self.all_permissions_allowed(origin, &required)
    }

    fn prompt_permissions_allowed(&self, origin: Option<&CefString>, requested: u32) -> bool {
        let flags = [
            (PermissionRequestTypes::CAMERA_STREAM.get_raw(), &[PermissionName::MediaVideo][..]),
            (PermissionRequestTypes::CAMERA_PAN_TILT_ZOOM.get_raw(), &[PermissionName::MediaVideo][..]),
            (PermissionRequestTypes::MIC_STREAM.get_raw(), &[PermissionName::MediaAudio][..]),
            (PermissionRequestTypes::GEOLOCATION.get_raw(), &[PermissionName::Geolocation][..]),
            (PermissionRequestTypes::NOTIFICATIONS.get_raw(), &[PermissionName::Notifications][..]),
            (PermissionRequestTypes::CLIPBOARD.get_raw(), &[PermissionName::ClipboardRead][..]),
            (PermissionRequestTypes::LOCAL_FONTS.get_raw(), &[PermissionName::LocalFonts][..]),
            (PermissionRequestTypes::IDLE_DETECTION.get_raw(), &[PermissionName::IdleDetection][..]),
            (PermissionRequestTypes::MIDI_SYSEX.get_raw(), &[PermissionName::Midi, PermissionName::MidiSysex][..]),
            (PermissionRequestTypes::POINTER_LOCK.get_raw(), &[PermissionName::PointerLock][..]),
            (PermissionRequestTypes::LOCAL_NETWORK.get_raw(), &[PermissionName::LocalNetwork][..]),
            (PermissionRequestTypes::LOCAL_NETWORK_ACCESS_DEPRECATED.get_raw(), &[PermissionName::LocalNetwork][..]),
            (PermissionRequestTypes::LOOPBACK_NETWORK.get_raw(), &[PermissionName::LoopbackNetwork][..]),
        ];
        let supported = flags.iter().fold(0, |mask, (flag, _)| mask | *flag);
        if requested == 0 || requested & !supported != 0 {
            return false;
        }

        let mut required = Vec::new();
        for (flag, permissions) in flags {
            if requested & flag != 0 {
                required.extend_from_slice(permissions);
            }
        }
        self.all_permissions_allowed(origin, &required)
    }
}
