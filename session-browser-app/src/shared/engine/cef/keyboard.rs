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
const MODIFIER_ALT: u32 = 8;
const MODIFIER_SHIFT: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BrowserShortcut {
    ToggleBookmark,
    GoBack,
    GoForward,
    Reload,
    ReloadWithoutCache,
}

fn classify_shortcut(event: &KeyboardInputEvent) -> Option<BrowserShortcut> {
    if event.type_ != KeyEventType::RAWKEYDOWN {
        return None;
    }

    let key = event.windows_key_code;
    let primary = event.modifiers & MODIFIER_PRIMARY != 0;
    let alt = event.modifiers & MODIFIER_ALT != 0;
    let shift = event.modifiers & MODIFIER_SHIFT != 0;

    match key {
        68 if primary => Some(BrowserShortcut::ToggleBookmark), // D
        37 if alt => Some(BrowserShortcut::GoBack),            // Left
        39 if alt => Some(BrowserShortcut::GoForward),          // Right
        82 if primary && shift => Some(BrowserShortcut::ReloadWithoutCache), // Shift+R
        82 if primary => Some(BrowserShortcut::Reload),         // R
        116 if shift => Some(BrowserShortcut::ReloadWithoutCache), // Shift+F5
        116 => Some(BrowserShortcut::Reload),                  // F5
        _ => None,
    }
}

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

            let Some(shortcut) = classify_shortcut(event) else {
                return 0;
            };
            let Some(browser) = browser else {
                return 1;
            };

            match shortcut {
                BrowserShortcut::GoBack => {
                    if browser.can_go_back() != 0 {
                        browser.go_back();
                    }
                }
                BrowserShortcut::GoForward => {
                    if browser.can_go_forward() != 0 {
                        browser.go_forward();
                    }
                }
                BrowserShortcut::Reload => browser.reload(),
                BrowserShortcut::ReloadWithoutCache => browser.reload_ignore_cache(),
                BrowserShortcut::ToggleBookmark => {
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
                        Ok(true) => eprintln!("Added current page to bookmarks"),
                        Ok(false) => eprintln!("Removed current page from bookmarks"),
                        Err(error) => eprintln!("Bookmark shortcut ignored: {error}"),
                    }
                }
            }

            // Browser shortcuts are handled here rather than forwarded to page scripts.
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(key_code: i32, modifiers: u32) -> KeyboardInputEvent {
        KeyboardInputEvent {
            type_: KeyEventType::RAWKEYDOWN,
            windows_key_code: key_code,
            modifiers,
            ..Default::default()
        }
    }

    #[test]
    fn browser_shortcuts_cover_bookmarks_navigation_and_reload() {
        assert_eq!(
            classify_shortcut(&key_event(68, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::ToggleBookmark)
        );
        assert_eq!(
            classify_shortcut(&key_event(37, MODIFIER_ALT)),
            Some(BrowserShortcut::GoBack)
        );
        assert_eq!(
            classify_shortcut(&key_event(39, MODIFIER_ALT)),
            Some(BrowserShortcut::GoForward)
        );
        assert_eq!(
            classify_shortcut(&key_event(82, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::Reload)
        );
        assert_eq!(
            classify_shortcut(&key_event(82, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ReloadWithoutCache)
        );
        assert_eq!(
            classify_shortcut(&key_event(116, 0)),
            Some(BrowserShortcut::Reload)
        );
    }

    #[test]
    fn key_up_events_do_not_trigger_browser_shortcuts() {
        let mut event = key_event(68, MODIFIER_PRIMARY);
        event.type_ = KeyEventType::KEYUP;
        assert_eq!(classify_shortcut(&event), None);
    }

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
