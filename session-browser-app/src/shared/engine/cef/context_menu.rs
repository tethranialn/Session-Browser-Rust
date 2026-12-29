//! Native page and link context-menu commands for the CEF browser.
use cef::*;
use crate::shared::{
    application::open_new_browser_window_at_url,
    engine::cef::SessionHandler,
    sessions::SessionContext,
    ui::toolbar::search_url,
};
use session_browser_core::navigation::{validate_navigation, ParsedNavigationTarget};
use std::{
    io::{self, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

const MENU_BACK: i32 = 8_100;
const MENU_FORWARD: i32 = 8_101;
const MENU_RELOAD: i32 = 8_102;
const MENU_PRINT: i32 = 8_103;
const MENU_BOOKMARK: i32 = 8_104;
const MENU_DOWNLOAD_LINK: i32 = 8_105;
const MENU_SEARCH_SELECTION: i32 = 8_106;
const MENU_OPEN_LINK_WINDOW: i32 = 8_107;
const MENU_OPEN_LINK_PRIVATE_WINDOW: i32 = 8_108;
const MENU_DOWNLOAD_IMAGE: i32 = 8_109;
const MENU_COPY_PAGE_ADDRESS: i32 = 8_110;
const MENU_COPY_LINK_ADDRESS: i32 = 8_111;
const MENU_COPY_IMAGE_ADDRESS: i32 = 8_112;

/// Copy URL text through the platform clipboard utility without invoking a shell.
/// The URL remains data passed on stdin, never part of a command string.
fn copy_to_clipboard(value: &str) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut child = Command::new("clip.exe").stdin(Stdio::piped()).spawn()?;

    #[cfg(target_os = "macos")]
    let mut child = Command::new("pbcopy").stdin(Stdio::piped()).spawn()?;

    #[cfg(all(unix, not(target_os = "macos")))]
    let mut child = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .spawn()
        .or_else(|_| {
            Command::new("xclip")
                .args(["-selection", "clipboard"])
                .stdin(Stdio::piped())
                .spawn()
        })?;

    let Some(mut stdin) = child.stdin.take() else {
        return Err(io::Error::other("clipboard process did not expose stdin"));
    };
    stdin.write_all(value.as_bytes())?;
    drop(stdin);

    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "clipboard utility exited with status {status}"
        )))
    }
}
const MAX_SEARCH_QUERY_CHARS: usize = 512;

static NEXT_BOOKMARK_ID: AtomicU64 = AtomicU64::new(0);

fn next_bookmark_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_BOOKMARK_ID.fetch_add(1, Ordering::Relaxed);
    format!("bookmark_{timestamp:x}_{sequence:x}")
}

fn allowed_group_url(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    raw_url: &str,
) -> bool {
    let Ok(url) = session_browser_core::core::security::parse_web_url(raw_url) else {
        return false;
    };
    let Ok(context) = session_context.lock() else {
        return false;
    };
    let Some(context) = context.as_ref() else {
        return false;
    };
    let Ok(policy) = context.navigation_policy(tab_id) else {
        return false;
    };
    let scheme = url.scheme();
    let hostname = url.host_str().unwrap_or_default();
    let target = ParsedNavigationTarget {
        scheme,
        hostname,
        has_username: !url.username().is_empty(),
        has_password: url.password().is_some(),
        is_about_blank: false,
    };
    validate_navigation(&policy, &target).is_ok()
}

wrap_context_menu_handler! {
    pub(super) struct SessionContextMenuHandler {
        session_context: Arc<Mutex<Option<SessionContext>>>,
        tab_id: String,
        inner: Arc<Mutex<SessionHandler>>,
    }

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            let (Some(browser), Some(params), Some(model)) = (browser, params, model) else {
                return;
            };

            model.add_separator();
            let back_label = CefString::from("Назад");
            let forward_label = CefString::from("Вперёд");
            let reload_label = CefString::from("Перезагрузить");
            let print_label = CefString::from("Печать");
            let bookmark_label = CefString::from("Добавить / убрать закладку");
            let download_label = CefString::from("Скачать ссылку");

            model.add_item(MENU_BACK, Some(&back_label));
            model.add_item(MENU_FORWARD, Some(&forward_label));
            model.add_item(MENU_RELOAD, Some(&reload_label));
            model.add_separator();
            model.add_item(MENU_PRINT, Some(&print_label));
            model.add_item(MENU_BOOKMARK, Some(&bookmark_label));

            model.set_enabled(MENU_BACK, browser.can_go_back());
            model.set_enabled(MENU_FORWARD, browser.can_go_forward());

            let anonymous = self
                .session_context
                .lock()
                .ok()
                .and_then(|context| context.as_ref().map(|context| context.is_anonymous_tab(&self.tab_id)))
                .unwrap_or(true);
            model.set_enabled(MENU_BOOKMARK, if anonymous { 0 } else { 1 });

            let selection = CefString::from(&params.selection_text()).to_string();
            if !selection.trim().is_empty() {
                let query = selection.trim().chars().take(64).collect::<String>();
                let label = CefString::from(format!("Искать «{query}» в Google").as_str());
                model.add_separator();
                model.add_item(MENU_SEARCH_SELECTION, Some(&label));
                let search = search_url(&query);
                model.set_enabled(
                    MENU_SEARCH_SELECTION,
                    if allowed_group_url(&self.session_context, &self.tab_id, &search) { 1 } else { 0 },
                );
            }

            let link_url = CefString::from(&params.link_url()).to_string();
            if !link_url.is_empty() {
                let open_link_label = CefString::from("Открыть ссылку в новом окне");
                let open_private_link_label = CefString::from("Открыть ссылку в анонимном окне");
                let copy_link_label = CefString::from("Копировать ссылку");
                model.add_separator();
                model.add_item(MENU_COPY_LINK_ADDRESS, Some(&copy_link_label));
                model.add_item(MENU_OPEN_LINK_WINDOW, Some(&open_link_label));
                model.add_item(MENU_OPEN_LINK_PRIVATE_WINDOW, Some(&open_private_link_label));
                model.add_item(MENU_DOWNLOAD_LINK, Some(&download_label));
                let allowed = if allowed_group_url(&self.session_context, &self.tab_id, &link_url) { 1 } else { 0 };
                model.set_enabled(MENU_COPY_LINK_ADDRESS, allowed);
                model.set_enabled(MENU_OPEN_LINK_WINDOW, allowed);
                model.set_enabled(MENU_OPEN_LINK_PRIVATE_WINDOW, allowed);
                model.set_enabled(MENU_DOWNLOAD_LINK, allowed);
            }

            let page_url = CefString::from(&params.page_url()).to_string();
            if allowed_group_url(&self.session_context, &self.tab_id, &page_url) {
                let copy_page_label = CefString::from("Копировать адрес страницы");
                model.add_separator();
                model.add_item(MENU_COPY_PAGE_ADDRESS, Some(&copy_page_label));
            }

            let image_url = CefString::from(&params.source_url()).to_string();
            if params.has_image_contents() != 0 && !image_url.is_empty() {
                let image_label = CefString::from("Сохранить изображение");
                let copy_image_label = CefString::from("Копировать адрес изображения");
                model.add_separator();
                model.add_item(MENU_COPY_IMAGE_ADDRESS, Some(&copy_image_label));
                model.add_item(MENU_DOWNLOAD_IMAGE, Some(&image_label));
                let allowed = if allowed_group_url(&self.session_context, &self.tab_id, &image_url) { 1 } else { 0 };
                model.set_enabled(MENU_COPY_IMAGE_ADDRESS, allowed);
                model.set_enabled(MENU_DOWNLOAD_IMAGE, allowed);
            }
        }

        fn on_context_menu_command(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            command_id: i32,
            _event_flags: EventFlags,
        ) -> i32 {
            match command_id {
                MENU_BACK => {
                    if let Some(browser) = browser {
                        if browser.can_go_back() != 0 {
                            browser.go_back();
                        }
                    }
                    1
                }
                MENU_FORWARD => {
                    if let Some(browser) = browser {
                        if browser.can_go_forward() != 0 {
                            browser.go_forward();
                        }
                    }
                    1
                }
                MENU_RELOAD => {
                    if let Some(browser) = browser {
                        browser.reload();
                    }
                    1
                }
                MENU_PRINT => {
                    if let Some(host) = browser.and_then(|browser| browser.host()) {
                        host.print();
                    }
                    1
                }
                MENU_BOOKMARK => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(frame) = browser.main_frame() else {
                        return 1;
                    };
                    let url = CefString::from(&frame.url()).to_string();
                    let Ok(mut context) = self.session_context.lock() else {
                        return 1;
                    };
                    let Some(context) = context.as_mut() else {
                        return 1;
                    };
                    let title = context.tab_title(&self.tab_id).unwrap_or(url.as_str()).to_owned();
                    if let Err(error) = context.toggle_bookmark(
                        &self.tab_id,
                        &next_bookmark_id(),
                        &url,
                        &title,
                    ) {
                        eprintln!("Context-menu bookmark command ignored: {error}");
                    }
                    1
                }
                MENU_COPY_PAGE_ADDRESS => {
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.page_url()).to_string();
                    if allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        if let Err(error) = copy_to_clipboard(&url) {
                            eprintln!("Failed to copy page address: {error}");
                        }
                    }
                    1
                }
                MENU_COPY_LINK_ADDRESS => {
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.link_url()).to_string();
                    if allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        if let Err(error) = copy_to_clipboard(&url) {
                            eprintln!("Failed to copy link address: {error}");
                        }
                    }
                    1
                }
                MENU_COPY_IMAGE_ADDRESS => {
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.source_url()).to_string();
                    if allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        if let Err(error) = copy_to_clipboard(&url) {
                            eprintln!("Failed to copy image address: {error}");
                        }
                    }
                    1
                }
                MENU_OPEN_LINK_WINDOW => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.link_url()).to_string();
                    if !allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        return 1;
                    }
                    let anonymous = self
                        .session_context
                        .lock()
                        .ok()
                        .and_then(|context| context.as_ref().map(|context| context.is_anonymous_tab(&self.tab_id)))
                        .unwrap_or(true);
                    if let Some(host) = browser.host() {
                        open_new_browser_window_at_url(
                            self.session_context.clone(),
                            self.inner.clone(),
                            &self.tab_id,
                            host.runtime_style(),
                            anonymous,
                            Some(url),
                        );
                    }
                    1
                }
                MENU_OPEN_LINK_PRIVATE_WINDOW => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.link_url()).to_string();
                    if !allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        return 1;
                    }
                    if let Some(host) = browser.host() {
                        open_new_browser_window_at_url(
                            self.session_context.clone(),
                            self.inner.clone(),
                            &self.tab_id,
                            host.runtime_style(),
                            true,
                            Some(url),
                        );
                    }
                    1
                }
                MENU_DOWNLOAD_IMAGE => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.source_url());
                    let raw_url = url.to_string();
                    if allowed_group_url(&self.session_context, &self.tab_id, &raw_url) {
                        if let Some(host) = browser.host() {
                            host.start_download(Some(&url));
                        }
                    }
                    1
                }
                MENU_DOWNLOAD_LINK => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.link_url());
                    let raw_url = url.to_string();
                    if allowed_group_url(&self.session_context, &self.tab_id, &raw_url) {
                        if let Some(host) = browser.host() {
                            host.start_download(Some(&url));
                        }
                    }
                    1
                }
                MENU_SEARCH_SELECTION => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let selection = CefString::from(&params.selection_text()).to_string();
                    let query = selection.trim().chars().take(MAX_SEARCH_QUERY_CHARS).collect::<String>();
                    let search = search_url(&query);
                    if allowed_group_url(&self.session_context, &self.tab_id, &search) {
                        if let Some(frame) = browser.main_frame() {
                            let url = CefString::from(search.as_str());
                            frame.load_url(Some(&url));
                        }
                    }
                    1
                }
                _ => 0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_menu_command_ids_are_unique_and_outside_cef_builtin_range() {
        let ids = [
            MENU_BACK,
            MENU_FORWARD,
            MENU_RELOAD,
            MENU_PRINT,
            MENU_BOOKMARK,
            MENU_DOWNLOAD_LINK,
            MENU_SEARCH_SELECTION,
            MENU_OPEN_LINK_WINDOW,
            MENU_OPEN_LINK_PRIVATE_WINDOW,
            MENU_DOWNLOAD_IMAGE,
            MENU_COPY_PAGE_ADDRESS,
            MENU_COPY_LINK_ADDRESS,
            MENU_COPY_IMAGE_ADDRESS,
        ];
        let unique: std::collections::BTreeSet<_> = ids.into_iter().collect();
        assert_eq!(unique.len(), ids.len());
        assert!(ids.iter().all(|id| *id >= 8_100));
    }

    #[test]
    fn selected_text_search_reuses_the_safe_search_url_encoder() {
        assert_eq!(
            search_url("rust browser"),
            "https://www.google.com/search?q=rust+browser"
        );
    }

    #[test]
    fn clipboard_menu_command_ids_are_unique() {
        let ids = [
            MENU_COPY_PAGE_ADDRESS,
            MENU_COPY_LINK_ADDRESS,
            MENU_COPY_IMAGE_ADDRESS,
        ];
        let unique: std::collections::BTreeSet<_> = ids.into_iter().collect();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn generated_bookmark_ids_are_unique_and_valid() {
        let first = next_bookmark_id();
        let second = next_bookmark_id();
        assert_ne!(first, second);
        assert!(first.starts_with("bookmark_"));
        assert!(first
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')));
    }
}
