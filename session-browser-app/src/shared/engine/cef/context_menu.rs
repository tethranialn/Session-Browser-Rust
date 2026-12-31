//! Native page and link context-menu commands for the CEF browser.
use cef::*;
use crate::shared::{
    application::{
        open_isolated_group_window, open_new_browser_window_at_url, open_tab_in_window,
        WindowTabState,
    },
    engine::cef::SessionHandler,
    sessions::SessionContext,
    ui::{resources, toolbar::search_url_with_provider},
};
use session_browser_core::navigation::{validate_navigation, ParsedNavigationTarget};
use session_browser_core::{permissions::canonical_origin, core::settings::SearchProvider};
use std::{
    io::{self, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use url::Url;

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
const MENU_CLEAR_SITE_DATA: i32 = 8_113;
const MENU_SITE_PERMISSIONS: i32 = 8_114;
const MENU_TOGGLE_MUTE: i32 = 8_115;
const MENU_TOGGLE_PIN: i32 = 8_116;
const MENU_DUPLICATE_TAB: i32 = 8_117;
const MENU_OPEN_LINK_ISOLATED_GROUP: i32 = 8_118;
const MENU_OPEN_PAGE_ISOLATED_GROUP: i32 = 8_119;
const MENU_OPEN_LINK_TAB: i32 = 8_120;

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

fn origin_for_page_url(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    canonical_origin(&parsed.origin().ascii_serialization())
}

fn clear_site_data_confirmation_script(action_url: &str) -> String {
    const SCRIPT: &str = r#"
(() => {
  const id = "__session_browser_clear_site_data";
  document.getElementById(id)?.remove();
  const panel = document.createElement("section");
  panel.id = id;
  panel.innerHTML = `
    <style>
      #__session_browser_clear_site_data {
        all: initial; position: fixed; inset: 18px 18px auto auto; z-index: 2147483647;
        width: min(390px, calc(100vw - 56px)); box-sizing: border-box;
        padding: 18px; border: 1px solid #68748e; border-radius: 14px;
        background: #171b25; color: #f3f5fa; box-shadow: 0 12px 44px rgba(0,0,0,.45);
        font: 13px Segoe UI, sans-serif;
      }
      #__session_browser_clear_site_data h2 { margin: 0 0 8px; font: 600 16px Segoe UI,sans-serif; }
      #__session_browser_clear_site_data p { margin: 0 0 12px; color: #bac2d3; line-height: 1.5; font: 12px Segoe UI,sans-serif; }
      #__session_browser_clear_site_data .buttons { display:flex; justify-content:flex-end; gap:8px; }
      #__session_browser_clear_site_data button { border:1px solid #596782; border-radius:8px; padding:8px 11px; background:#293247; color:white; cursor:pointer; font:12px Segoe UI,sans-serif; }
      #__session_browser_clear_site_data button.danger { background:#813c4a; border-color:#a95c6b; }
    </style>
    <h2>Очистить данные этого сайта?</h2>
    <p>Будут удалены cookies, local/session storage, IndexedDB, Cache Storage и регистрации Service Worker для текущего сайта. Также будут удалены сохранённые разрешения этого сайта в текущей группе. Парольные данные менеджера аккаунтов не затрагиваются.</p>
    <div class="buttons">
      <button type="button" data-cancel>Отмена</button>
      <button type="button" class="danger" data-clear>Очистить данные</button>
    </div>
  `;
  document.documentElement.appendChild(panel);
  panel.querySelector("[data-cancel]").addEventListener("click", () => panel.remove());
  panel.querySelector("[data-clear]").addEventListener("click", () => {
    window.location.href = "__ACTION_URL__";
  });
})();
"#;
    SCRIPT.replace("__ACTION_URL__", action_url)
}

wrap_context_menu_handler! {
    pub(super) struct SessionContextMenuHandler {
        session_context: Arc<Mutex<Option<SessionContext>>>,
        tab_id: String,
        inner: Arc<Mutex<SessionHandler>>,
        internal_pages: Arc<Mutex<std::collections::HashSet<String>>>,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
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
            let clear_site_data_label = CefString::from("Очистить данные сайта…");
            let site_permissions_label = CefString::from("Разрешения сайта…");
            let mute_label = CefString::from(
                if browser.host().is_some_and(|host| host.is_audio_muted() != 0) {
                    "Включить звук вкладки"
                } else {
                    "Отключить звук вкладки"
                },
            );
            let pinned = self
                .session_context
                .lock()
                .ok()
                .and_then(|context| context.as_ref().map(|context| context.is_tab_pinned(&self.tab_id)))
                .unwrap_or(false);
            let pin_label = CefString::from(if pinned {
                "Открепить вкладку"
            } else {
                "Закрепить вкладку"
            });
            let duplicate_label = CefString::from("Дублировать вкладку");

            model.add_item(MENU_BACK, Some(&back_label));
            model.add_item(MENU_FORWARD, Some(&forward_label));
            model.add_item(MENU_RELOAD, Some(&reload_label));
            model.add_item(MENU_TOGGLE_MUTE, Some(&mute_label));
            model.add_item(MENU_TOGGLE_PIN, Some(&pin_label));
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
                let provider = selected_search_provider(&self.session_context);
                let label = CefString::from(
                    format!("Искать «{query}» в {}", provider.label()).as_str(),
                );
                model.add_separator();
                model.add_item(MENU_SEARCH_SELECTION, Some(&label));
                let search = search_url_with_provider(provider, &query);
                model.set_enabled(
                    MENU_SEARCH_SELECTION,
                    if allowed_group_url(&self.session_context, &self.tab_id, &search) { 1 } else { 0 },
                );
            }

            let link_url = CefString::from(&params.link_url()).to_string();
            if !link_url.is_empty() {
                let open_link_tab_label = CefString::from("Открыть ссылку в новой вкладке");
                let open_link_label = CefString::from("Открыть ссылку в новом окне");
                let open_private_link_label = CefString::from("Открыть ссылку в анонимном окне");
                let copy_link_label = CefString::from("Копировать ссылку");
                let isolated_link_label = CefString::from("Открыть ссылку в изолированной группе");
                model.add_separator();
                model.add_item(MENU_COPY_LINK_ADDRESS, Some(&copy_link_label));
                model.add_item(MENU_OPEN_LINK_TAB, Some(&open_link_tab_label));
                model.add_item(MENU_OPEN_LINK_WINDOW, Some(&open_link_label));
                model.add_item(MENU_OPEN_LINK_PRIVATE_WINDOW, Some(&open_private_link_label));
                model.add_item(MENU_OPEN_LINK_ISOLATED_GROUP, Some(&isolated_link_label));
                model.add_item(MENU_DOWNLOAD_LINK, Some(&download_label));
                let allowed = if allowed_group_url(&self.session_context, &self.tab_id, &link_url) { 1 } else { 0 };
                model.set_enabled(MENU_COPY_LINK_ADDRESS, allowed);
                model.set_enabled(MENU_OPEN_LINK_TAB, allowed);
                model.set_enabled(MENU_OPEN_LINK_WINDOW, allowed);
                model.set_enabled(MENU_OPEN_LINK_PRIVATE_WINDOW, allowed);
                model.set_enabled(MENU_OPEN_LINK_ISOLATED_GROUP, allowed);
                model.set_enabled(MENU_DOWNLOAD_LINK, allowed);
            }

            let page_url = CefString::from(&params.page_url()).to_string();
            if origin_for_page_url(&page_url)
                .filter(|_| allowed_group_url(&self.session_context, &self.tab_id, &page_url))
                .is_some()
            {
                model.add_separator();
                model.add_item(MENU_SITE_PERMISSIONS, Some(&site_permissions_label));
                model.add_item(MENU_CLEAR_SITE_DATA, Some(&clear_site_data_label));
            }
            if allowed_group_url(&self.session_context, &self.tab_id, &page_url) {
                let copy_page_label = CefString::from("Копировать адрес страницы");
                let isolated_page_label = CefString::from("Открыть страницу в изолированной группе");
                model.add_separator();
                model.add_item(MENU_DUPLICATE_TAB, Some(&duplicate_label));
                model.add_item(MENU_OPEN_PAGE_ISOLATED_GROUP, Some(&isolated_page_label));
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
                MENU_TOGGLE_MUTE => {
                    if let Some(host) = browser.and_then(|browser| browser.host()) {
                        let muted = host.is_audio_muted() != 0;
                        host.set_audio_muted(if muted { 0 } else { 1 });
                    }
                    1
                }
                MENU_TOGGLE_PIN => {
                    let Ok(mut context) = self.session_context.lock() else {
                        return 1;
                    };
                    let Some(context) = context.as_mut() else {
                        return 1;
                    };
                    let pinned = context.is_tab_pinned(&self.tab_id);
                    if let Err(error) = context.set_tab_pinned(&self.tab_id, !pinned) {
                        eprintln!("Could not change pinned-tab state: {error}");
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
                MENU_SITE_PERMISSIONS => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let page_url = CefString::from(&params.page_url()).to_string();
                    let Some(origin) = origin_for_page_url(&page_url) else {
                        return 1;
                    };
                    if !allowed_group_url(&self.session_context, &self.tab_id, &page_url) {
                        return 1;
                    }
                    let permissions_url = {
                        let Ok(context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(context) = context.as_ref() else {
                            return 1;
                        };
                        let permissions = context.site_permissions(&self.tab_id, &origin);
                        let can_edit = !context.is_anonymous_tab(&self.tab_id);
                        let inherited_defaults = crate::shared::sessions::context::SITE_PERMISSION_NAMES
                            .iter()
                            .copied()
                            .map(|permission| (
                                permission,
                                if can_edit {
                                    context.permission_default(&self.tab_id, permission)
                                } else {
                                    session_browser_core::permissions::PermissionDefault::Ask
                                },
                            ))
                            .collect::<Vec<_>>();
                        resources::site_permissions_page_url(
                            &origin,
                            &permissions,
                            &inherited_defaults,
                            can_edit,
                        )
                    };
                    if let Ok(mut pages) = self.internal_pages.lock() {
                        if pages.len() >= 8 && !pages.contains(&permissions_url) {
                            pages.clear();
                        }
                        pages.insert(permissions_url.clone());
                    }
                    if let Some(frame) = browser.main_frame() {
                        let permissions_url = CefString::from(permissions_url.as_str());
                        frame.load_url(Some(&permissions_url));
                    }
                    1
                }
                MENU_CLEAR_SITE_DATA => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let page_url = CefString::from(&params.page_url()).to_string();
                    let Some(origin) = origin_for_page_url(&page_url) else {
                        return 1;
                    };
                    if !allowed_group_url(&self.session_context, &self.tab_id, &page_url) {
                        return 1;
                    }
                    let hex_origin = origin
                        .as_bytes()
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>();
                    let action_url = format!(
                        "https://session-browser.invalid/site-data/clear/{hex_origin}"
                    );
                    if let Ok(mut pages) = self.internal_pages.lock() {
                        if pages.len() >= 8 && !pages.contains(&action_url) {
                            pages.clear();
                        }
                        pages.insert(action_url.clone());
                    }
                    if let Some(frame) = browser.main_frame() {
                        let script = clear_site_data_confirmation_script(&action_url);
                        let script = CefString::from(script.as_str());
                        let source = CefString::from("https://session-browser.invalid/clear-site-data-confirmation");
                        frame.execute_java_script(Some(&script), Some(&source), 0);
                    }
                    1
                }
                MENU_OPEN_LINK_ISOLATED_GROUP => {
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
                        open_isolated_group_window(
                            self.session_context.clone(),
                            self.inner.clone(),
                            host.runtime_style(),
                            &url,
                        );
                    }
                    1
                }
                MENU_OPEN_PAGE_ISOLATED_GROUP => {
                    let Some(browser) = browser else {
                        return 1;
                    };
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.page_url()).to_string();
                    if !allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        return 1;
                    }
                    if let Some(host) = browser.host() {
                        open_isolated_group_window(
                            self.session_context.clone(),
                            self.inner.clone(),
                            host.runtime_style(),
                            &url,
                        );
                    }
                    1
                }
                MENU_DUPLICATE_TAB => {
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.page_url()).to_string();
                    if !allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        return 1;
                    }
                    if !open_tab_in_window(&self.tab_state, &self.tab_id, Some(url.clone())) {
                        if let Some(browser) = browser {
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
                        }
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
                MENU_OPEN_LINK_TAB => {
                    let Some(params) = params else {
                        return 1;
                    };
                    let url = CefString::from(&params.link_url()).to_string();
                    if !allowed_group_url(&self.session_context, &self.tab_id, &url) {
                        return 1;
                    }
                    if !open_tab_in_window(&self.tab_state, &self.tab_id, Some(url.clone())) {
                        if let Some(browser) = browser {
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
                    let provider = selected_search_provider(&self.session_context);
                    let search = search_url_with_provider(provider, &query);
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

fn selected_search_provider(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
) -> SearchProvider {
    session_context
        .lock()
        .ok()
        .and_then(|context| {
            context
                .as_ref()
                .map(|context| context.settings().search_provider)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::ui::toolbar::search_url;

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
            MENU_OPEN_LINK_TAB,
            MENU_OPEN_LINK_PRIVATE_WINDOW,
            MENU_DOWNLOAD_IMAGE,
            MENU_COPY_PAGE_ADDRESS,
            MENU_COPY_LINK_ADDRESS,
            MENU_COPY_IMAGE_ADDRESS,
            MENU_CLEAR_SITE_DATA,
            MENU_SITE_PERMISSIONS,
            MENU_TOGGLE_MUTE,
            MENU_TOGGLE_PIN,
            MENU_DUPLICATE_TAB,
            MENU_OPEN_LINK_ISOLATED_GROUP,
            MENU_OPEN_PAGE_ISOLATED_GROUP,
        ];
        let unique: std::collections::BTreeSet<_> = ids.into_iter().collect();
        assert_eq!(unique.len(), ids.len());
        assert!(ids.iter().all(|id| *id >= 8_100));
    }

    #[test]
    fn site_permission_menu_command_is_unique_and_has_a_stable_id() {
        let ids = [
            MENU_BACK, MENU_FORWARD, MENU_RELOAD, MENU_PRINT, MENU_BOOKMARK,
            MENU_DOWNLOAD_LINK, MENU_SEARCH_SELECTION, MENU_OPEN_LINK_WINDOW, MENU_OPEN_LINK_TAB,
            MENU_OPEN_LINK_PRIVATE_WINDOW, MENU_DOWNLOAD_IMAGE, MENU_COPY_PAGE_ADDRESS,
            MENU_COPY_LINK_ADDRESS, MENU_COPY_IMAGE_ADDRESS, MENU_CLEAR_SITE_DATA,
            MENU_SITE_PERMISSIONS,
            MENU_TOGGLE_MUTE,
            MENU_TOGGLE_PIN,
        ];
        let unique: std::collections::BTreeSet<_> = ids.into_iter().collect();
        assert_eq!(unique.len(), ids.len());
        assert_eq!(MENU_SITE_PERMISSIONS, 8_114);
        assert_eq!(MENU_TOGGLE_MUTE, 8_115);
        assert_eq!(MENU_TOGGLE_PIN, 8_116);
        assert_eq!(MENU_DUPLICATE_TAB, 8_117);
        assert_eq!(MENU_OPEN_LINK_ISOLATED_GROUP, 8_118);
        assert_eq!(MENU_OPEN_PAGE_ISOLATED_GROUP, 8_119);
        assert_eq!(MENU_OPEN_LINK_TAB, 8_120);
    }

    #[test]
    fn site_data_action_origin_is_canonical_and_http_only() {
        assert_eq!(
            origin_for_page_url("https://example.com/path?q=1"),
            Some("https://example.com".into())
        );
        assert_eq!(
            origin_for_page_url("http://localhost:3000/settings"),
            Some("http://localhost:3000".into())
        );
        assert_eq!(origin_for_page_url("javascript:alert(1)"), None);
        assert_eq!(origin_for_page_url("file:///tmp/test"), None);
        assert_eq!(origin_for_page_url("https://user:pass@example.com/"), None);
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
