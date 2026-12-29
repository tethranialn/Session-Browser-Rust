//! CEF keyboard shortcuts that operate on the owning browser tab.
use crate::shared::sessions::SessionContext;
use cef::*;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "macos")]
const MODIFIER_PRIMARY: u32 = 128; // Command
#[cfg(not(target_os = "macos"))]
const MODIFIER_PRIMARY: u32 = 4; // Control

static NEXT_BOOKMARK_ID: AtomicU64 = AtomicU64::new(0);

fn next_bookmark_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_BOOKMARK_ID.fetch_add(1, Ordering::Relaxed);
    format!("bookmark_{timestamp:x}_{sequence:x}")
}

wrap_input_handler! {
    pub(super) struct SessionKeyboardHandler {
        session_context: Arc<Mutex<Option<SessionContext>>>,
        tab_id: String,
    }

    impl InputHandler {
        fn on_pre_keyboard_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&KeyboardInputEvent>,
            _context: Option<&InputEventContext>,
            _is_keyboard_shortcut: Option<&mut i32>,
        ) -> i32 {
            let Some(event) = event else {
                return 0;
            };

            let is_key_down = event.type_ == KeyEventType::RAWKEYDOWN;
            let is_bookmark_shortcut = event.windows_key_code == 68
                && event.modifiers & MODIFIER_PRIMARY != 0;
            if !is_key_down || !is_bookmark_shortcut {
                return 0;
            }

            let Some(browser) = browser else {
                return 1;
            };
            let Some(frame) = browser.main_frame() else {
                return 1;
            };
            let url = CefString::from(&frame.url()).to_string();

            let Ok(mut session_context) = self.session_context.lock() else {
                return 1;
            };
            let Some(session_context) = session_context.as_mut() else {
                return 1;
            };
            let title = session_context
                .tab_title(&self.tab_id)
                .unwrap_or(url.as_str())
                .to_owned();

            match session_context.toggle_bookmark(
                &self.tab_id,
                &next_bookmark_id(),
                &url,
                &title,
            ) {
                Ok(true) => eprintln!("Added bookmark: {url}"),
                Ok(false) => eprintln!("Removed bookmark: {url}"),
                Err(error) => eprintln!("Bookmark shortcut ignored: {error}"),
            }

            // Do not also trigger the website's own Ctrl/Cmd+D handler.
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_bookmark_ids_are_unique_and_valid_record_ids() {
        let first = next_bookmark_id();
        let second = next_bookmark_id();
        assert_ne!(first, second);
        assert!(first.starts_with("bookmark_"));
        assert!(first.len() <= 96);
        assert!(first
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')));
    }
}
