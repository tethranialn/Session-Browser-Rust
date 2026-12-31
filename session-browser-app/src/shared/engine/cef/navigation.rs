use crate::shared::{
    application::open_group_in_new_window,
    engine::cef::handler::SessionHandler,
    sessions::SessionContext,
    storage::application_data_dir,
    ui::resources,
};
use cef::*;
use session_browser_core::tabs::GroupKind;
use url::Url;
use session_browser_core::{
    core::settings::{SearchProvider, Theme},
    data::{downloads::sanitize_download_file_name, DownloadStatus},
    data::password_vault::MAX_PASSWORD_CSV_BYTES,
    navigation::{GroupNavigationPolicy, ParsedNavigationTarget, validate_navigation},
    permissions::{PermissionDecision, PermissionDefault, PermissionName, canonical_origin},
};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fs,
    path::Path,
    process::Command,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroize;

wrap_request_handler! {
    pub(super) struct SessionNavigationRequestHandler {
        navigation_policy: GroupNavigationPolicy,
        start_page_url: String,
        internal_pages: Arc<Mutex<HashSet<String>>>,
        session_context: Arc<Mutex<Option<SessionContext>>>,
        inner: Arc<Mutex<SessionHandler>>,
        tab_id: String,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let Some(request) = request else {
                return 1;
            };

            let url = CefString::from(&request.url()).to_string();

            if let Some(origin) = parse_site_data_action(&url) {
                let source_origin = frame.as_ref().and_then(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    let parsed = Url::parse(&source_url).ok()?;
                    if !matches!(parsed.scheme(), "http" | "https") {
                        return None;
                    }
                    session_browser_core::permissions::canonical_origin(
                        &parsed.origin().ascii_serialization(),
                    )
                });
                let is_authorized = user_gesture != 0
                    && frame.as_ref().is_some_and(|frame| frame.is_main() != 0)
                    && source_origin.as_deref() == Some(origin.as_str())
                    && self.internal_pages.lock().is_ok_and(|mut pages| pages.remove(&url));

                if is_authorized {
                    let cookie_manager = {
                        let Ok(mut guard) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(context) = guard.as_mut() else {
                            return 1;
                        };
                        let manager = context
                            .context_for_tab(&self.tab_id)
                            .ok()
                            .and_then(|request_context| request_context.cookie_manager(None));
                        if let Err(error) = context.clear_site_permissions(&self.tab_id, &origin) {
                            eprintln!("Could not clear site permission rules: {error}");
                        }
                        manager
                    };

                    if let Some(cookie_manager) = cookie_manager {
                        let origin_string = CefString::from(origin.as_str());
                        cookie_manager.delete_cookies(Some(&origin_string), None, None);
                        cookie_manager.flush_store(None);
                    }

                    if let Some(frame) = frame {
                        let script = CefString::from(CLEAR_SITE_STORAGE_SCRIPT);
                        let source = CefString::from("https://session-browser.invalid/clear-site-storage");
                        frame.execute_java_script(Some(&script), Some(&source), 0);
                    }
                }
                // This is a one-shot, native context-menu confirmation route.
                return 1;
            }

            if let Some(action) = parse_find_action(&url) {
                let allowed = frame
                    .as_ref()
                    .is_some_and(|frame| frame.is_main() != 0)
                    && user_gesture != 0;
                if allowed {
                    if let Some(browser) = browser {
                        if let Some(host) = browser.host() {
                            match action {
                                FindAction::Close => host.stop_finding(1),
                                FindAction::Search {
                                    text,
                                    forward,
                                    match_case,
                                    find_next,
                                } => {
                                    let text = CefString::from(text.as_str());
                                    host.find(
                                        Some(&text),
                                        if forward { 1 } else { 0 },
                                        if match_case { 1 } else { 0 },
                                        if find_next { 1 } else { 0 },
                                    );
                                }
                            }
                        }
                    }
                }
                // Do not navigate away from the page to execute an in-page find command.
                return 1;
            }

            if let Some((download_id, action)) = parse_download_action(&url) {
                let source_is_registered = frame.as_ref().is_some_and(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages.lock().is_ok_and(|pages| {
                        is_authorized_action_source(
                            &source_url,
                            frame.is_main() != 0,
                            user_gesture != 0,
                            &pages,
                        )
                    })
                });
                if source_is_registered {
                    match action {
                        DownloadAction::Open | DownloadAction::Reveal => {
                            if let Err(error) = open_download_action(
                                &self.session_context,
                                &self.tab_id,
                                download_id,
                                action == DownloadAction::Reveal,
                            ) {
                                eprintln!("Could not open downloaded file: {error}");
                            }
                        }
                        DownloadAction::Pause | DownloadAction::Resume | DownloadAction::Cancel => {
                            match apply_download_control(
                                &self.session_context,
                                &self.inner,
                                &self.tab_id,
                                download_id,
                                action,
                            ) {
                                Ok(page_url) => {
                                    if let Ok(mut pages) = self.internal_pages.lock() {
                                        if pages.len() >= 8 && !pages.contains(&page_url) {
                                            pages.clear();
                                        }
                                        pages.insert(page_url.clone());
                                    }
                                    if let Some(frame) = frame {
                                        let page_url = CefString::from(page_url.as_str());
                                        frame.load_url(Some(&page_url));
                                    }
                                }
                                Err(error) => {
                                    eprintln!("Could not control download: {error}");
                                }
                            }
                        }
                    }
                }
                // Never let the browser navigate to this browser-internal command host.
                return 1;
            }

            if let Some(action) = parse_site_permission_action(&url) {
                let source_is_registered = frame.as_ref().is_some_and(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages.lock().is_ok_and(|pages| {
                        is_authorized_action_source(
                            &source_url,
                            frame.is_main() != 0,
                            user_gesture != 0,
                            &pages,
                        )
                    })
                });
                if source_is_registered {
                    match apply_site_permission_action(
                        &self.session_context,
                        &self.tab_id,
                        action,
                    ) {
                        Ok(page_url) => {
                            if let Ok(mut pages) = self.internal_pages.lock() {
                                if pages.len() >= 8 && !pages.contains(&page_url) {
                                    pages.clear();
                                }
                                pages.insert(page_url.clone());
                            }
                            if let Some(frame) = frame {
                                let page_url = CefString::from(page_url.as_str());
                                frame.load_url(Some(&page_url));
                            }
                        }
                        Err(error) => {
                            eprintln!("Could not update site permissions: {error}");
                        }
                    }
                }
                // One-shot command route; never allow it to load as a normal page.
                return 1;
            }

            if let Some(action) = parse_group_action(&url) {
                let authorized = frame.as_ref().is_some_and(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages.lock().is_ok_and(|pages| {
                        is_authorized_action_source(
                            &source_url,
                            frame.is_main() != 0,
                            user_gesture != 0,
                            &pages,
                        )
                    })
                });
                if authorized {
                    match action {
                        GroupAction::Open(group_id) => {
                            let allowed = self.session_context.lock().is_ok_and(|guard| {
                                guard.as_ref().is_some_and(|context| {
                                    !context.is_anonymous_tab(&self.tab_id)
                                        && context.workspace().group(&group_id).is_some()
                                })
                            });
                            let runtime_style = browser.as_ref()
                                .and_then(|browser| browser.host())
                                .map(|host| host.runtime_style());
                            if allowed {
                                if let Some(runtime_style) = runtime_style {
                                    open_group_in_new_window(
                                        self.session_context.clone(),
                                        self.inner.clone(),
                                        &group_id,
                                        runtime_style,
                                    );
                                }
                            }
                        }
                        action => {
                            match apply_group_action(&self.session_context, &self.tab_id, action) {
                                Ok(page_url) => {
                                    if let Ok(mut pages) = self.internal_pages.lock() {
                                        if pages.len() >= 8 && !pages.contains(&page_url) {
                                            pages.clear();
                                        }
                                        pages.insert(page_url.clone());
                                    }
                                    if let Some(frame) = frame {
                                        let page_url = CefString::from(page_url.as_str());
                                        frame.load_url(Some(&page_url));
                                    }
                                }
                                Err(error) => eprintln!("Could not update workspace groups: {error}"),
                            }
                        }
                    }
                }
                return 1;
            }

            if let Some(entry_id) = parse_password_autofill_action(&url) {
                let origin = frame.as_ref().and_then(|frame| {
                    (frame.is_main() != 0 && user_gesture != 0)
                        .then(|| CefString::from(&frame.url()).to_string())
                        .and_then(|source| web_origin(&source))
                });
                if let Some(origin) = origin.as_deref() {
                    let store = self.session_context.lock().ok().and_then(|guard| {
                        guard.as_ref().and_then(|context| {
                            (!context.is_anonymous_tab(&self.tab_id))
                                .then(|| context.password_vault().clone())
                        })
                    });
                    if let Some(store) = store {
                        if store.status().unlocked {
                            let username = store.entries().ok().and_then(|entries| {
                                entries.into_iter()
                                    .find(|entry| entry.id == entry_id && entry.origin == origin)
                                    .map(|entry| entry.username)
                            });
                            if let Some(username) = username {
                                if let (Ok(password), Some(frame)) =
                                    (store.reveal_password(&entry_id), frame)
                                {
                                    fill_saved_login_in_frame(
                                        frame,
                                        &username,
                                        password.expose(),
                                    );
                                }
                            }
                        }
                    }
                }
                // One-time fill command is never navigated to or added to history.
                return 1;
            }

            if let Some((token, save)) = parse_password_candidate_action(&url) {
                let origin = frame.as_ref().and_then(|frame| {
                    (frame.is_main() != 0 && user_gesture != 0)
                        .then(|| CefString::from(&frame.url()).to_string())
                        .and_then(|source| web_origin(&source))
                });
                let result = if let Some(origin) = origin.as_deref() {
                    let store = self.session_context.lock().ok().and_then(|guard| {
                        guard.as_ref().and_then(|context| {
                            (!context.is_anonymous_tab(&self.tab_id))
                                .then(|| context.password_vault().clone())
                        })
                    });
                    match store {
                        Some(store) if save => store.save_pending_password_candidate(
                            &token, &self.tab_id, origin
                        ).map(|_| true),
                        Some(store) => Ok(store.dismiss_password_candidate(
                            &token, &self.tab_id, origin
                        )),
                        _ => Ok(false),
                    }
                } else {
                    Ok(false)
                };
                if let Some(frame) = frame {
                    let message = match result {
                        Ok(true) if save => "Пароль сохранён в защищённом хранилище.",
                        Ok(true) => "Предложение сохранить пароль закрыто.",
                        Ok(false) => "Предложение сохранить пароль больше не действует.",
                        Err(_) => "Не удалось сохранить пароль. Проверьте, что хранилище разблокировано.",
                    };
                    let encoded = serde_json::to_string(message)
                        .unwrap_or_else(|_| "\"Готово\"".to_owned());
                    let script = format!(
                        "(()=>{{const h=document.getElementById('__session_browser_password_prompt_host');if(h)h.remove();const n=document.createElement('div');n.textContent={encoded};n.style.cssText='position:fixed;z-index:2147483647;right:18px;bottom:18px;padding:12px 16px;border-radius:10px;background:#1c2332;color:#fff;font:14px Segoe UI,sans-serif;box-shadow:0 6px 28px #0008';document.documentElement.appendChild(n);setTimeout(()=>n.remove(),3500);}})();"
                    );
                    let script = CefString::from(script.as_str());
                    let source = CefString::from("https://session-browser.invalid/password-save-result");
                    frame.execute_java_script(Some(&script), Some(&source), 0);
                }
                return 1;
            }

            if url == "https://session-browser.invalid/vault/open" {
                let authorized = frame.as_ref().is_some_and(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages.lock().is_ok_and(|pages| {
                        is_authorized_action_source(
                            &source_url,
                            frame.is_main() != 0,
                            user_gesture != 0,
                            &pages,
                        )
                    })
                });
                if authorized {
                    match password_vault_page_for_tab(&self.session_context, &self.tab_id, None) {
                        Ok(page_url) => {
                            if let Ok(mut pages) = self.internal_pages.lock() {
                                if pages.len() >= 8 && !pages.contains(&page_url) {
                                    pages.clear();
                                }
                                pages.insert(page_url.clone());
                            }
                            if let Some(frame) = frame {
                                let page_url = CefString::from(page_url.as_str());
                                frame.load_url(Some(&page_url));
                            }
                        }
                        Err(error) => eprintln!("Could not open password vault: {error}"),
                    }
                }
                return 1;
            }

            if let Some(action) = parse_password_vault_action(&url) {
                let source_is_registered = frame.as_ref().is_some_and(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages.lock().is_ok_and(|pages| {
                        is_authorized_action_source(
                            &source_url,
                            frame.is_main() != 0,
                            user_gesture != 0,
                            &pages,
                        )
                    })
                });
                if source_is_registered {
                    let method = CefString::from(&request.method()).to_string();
                    let content_type_name = CefString::from("Content-Type");
                    let content_type =
                        CefString::from(&request.header_by_name(Some(&content_type_name))).to_string();
                    if method.eq_ignore_ascii_case("POST")
                        && content_type
                            .to_ascii_lowercase()
                            .starts_with("application/x-www-form-urlencoded")
                    {
                        if let Some(mut body) = read_vault_post_body(request) {
                            let mut fields = parse_vault_form_fields(&body, action);
                            body.zeroize();
                            if let Some(fields) = fields.as_mut() {
                                let result = apply_password_vault_action(
                                    &self.session_context,
                                    &self.tab_id,
                                    action,
                                    fields,
                                );
                                let page_url = match result {
                                    Ok(page_url) => page_url,
                                    Err(error) => {
                                        eprintln!("Password vault action rejected: {error}");
                                        let notice = "Операция не выполнена. Проверьте данные и состояние хранилища.";
                                        password_vault_page_for_tab(
                                            &self.session_context,
                                            &self.tab_id,
                                            Some(notice),
                                        )
                                        .unwrap_or_else(|page_error| {
                                            eprintln!("Could not render password vault: {page_error}");
                                            resources::password_vault_page_url(None, &[], Some(notice))
                                        })
                                    }
                                };
                                if let Ok(mut pages) = self.internal_pages.lock() {
                                    if pages.len() >= 8 && !pages.contains(&page_url) {
                                        pages.clear();
                                    }
                                    pages.insert(page_url.clone());
                                }
                                if let Some(frame) = frame {
                                    let page_url = CefString::from(page_url.as_str());
                                    frame.load_url(Some(&page_url));
                                }
                            }
                        }
                    }
                }
                // Vault actions are one-shot and may only originate from the
                // registered browser-owned manager page. Never load the route.
                return 1;
            }

            if let Some(action) = parse_settings_action(&url) {
                let source_is_registered = frame.as_ref().is_some_and(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages.lock().is_ok_and(|pages| {
                        is_authorized_action_source(
                            &source_url,
                            frame.is_main() != 0,
                            user_gesture != 0,
                            &pages,
                        )
                    })
                });
                if source_is_registered {
                    match apply_settings_action(
                        &self.session_context,
                        &self.inner,
                        &self.tab_id,
                        action,
                    ) {
                        Ok(page_url) => {
                            if let Ok(mut pages) = self.internal_pages.lock() {
                                if pages.len() >= 8 && !pages.contains(&page_url) {
                                    pages.clear();
                                }
                                pages.insert(page_url.clone());
                            }
                            if let Some(frame) = frame {
                                let page_url = CefString::from(page_url.as_str());
                                frame.load_url(Some(&page_url));
                            }
                        }
                        Err(error) => {
                            eprintln!("Could not update browser settings: {error}");
                        }
                    }
                }
                return 1;
            }

            if let Some(action) = parse_library_action(&url) {
                let source_is_registered = frame.as_ref().is_some_and(|frame| {
                    if frame.is_main() == 0 || user_gesture == 0 {
                        return false;
                    }
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages
                        .lock()
                        .is_ok_and(|pages| pages.contains(&source_url))
                });
                if source_is_registered {
                    match apply_library_action(&self.session_context, &self.tab_id, action) {
                        Ok(page_url) => {
                            if let Ok(mut pages) = self.internal_pages.lock() {
                                if pages.len() >= 8 && !pages.contains(&page_url) {
                                    pages.clear();
                                }
                                pages.insert(page_url.clone());
                            }
                            if let Some(frame) = frame {
                                let page_url = CefString::from(page_url.as_str());
                                frame.load_url(Some(&page_url));
                            }
                        }
                        Err(error) => {
                            eprintln!("Could not update browser library: {error}");
                        }
                    }
                }
                return 1;
            }

            // Allow the one bundled application page. All external top-level
            // navigation is validated against the owning tab's group policy.
            if url == self.start_page_url {
                return 0;
            }

            // App-generated data pages stay allowlisted for this tab so refresh
            // and back/forward navigation continue to work. Registration remains
            // private to the client and is bounded by the keyboard handler.
            if let Ok(internal_pages) = self.internal_pages.lock() {
                if internal_pages.contains(&url) {
                    return 0;
                }
            }

            let url_string = CefString::from(url.as_str());
            let mut parts = Urlparts::default();
            if parse_url(Some(&url_string), Some(&mut parts)) == 0 {
                return 1;
            }

            let scheme = parts.scheme.to_string();
            let hostname = parts.host.to_string();
            let username = parts.username.to_string();
            let password = parts.password.to_string();
            let target = ParsedNavigationTarget {
                scheme: &scheme,
                hostname: &hostname,
                has_username: !username.is_empty(),
                has_password: !password.is_empty(),
                is_about_blank: url == "about:blank",
            };

            let allowed = validate_navigation(&self.navigation_policy, &target).is_ok();
            if allowed && user_gesture != 0 {
                capture_submitted_password_candidate(
                    request,
                    frame.as_deref(),
                    &self.session_context,
                    &self.tab_id,
                );
            }
            if allowed { 0 } else { 1 }
        }
    }
}


const DOWNLOAD_ACTION_PREFIX: &str = "https://session-browser.invalid/downloads/";

#[derive(Clone, Debug, Eq, PartialEq)]
enum FindAction {
    Close,
    Search {
        text: String,
        forward: bool,
        match_case: bool,
        find_next: bool,
    },
}

fn parse_find_action(url: &str) -> Option<FindAction> {
    let path = url.strip_prefix("https://session-browser.invalid/find/")?;
    if path == "close" {
        return Some(FindAction::Close);
    }
    let (encoded_text, query) = path.split_once('?')?;
    let text = decode_query_component(encoded_text)?;
    if text.trim().is_empty() || text.chars().count() > 1024 {
        return None;
    }
    let values = parse_form_query(query, &["direction", "match", "next"])?;
    let forward = match values.get("direction")?.as_str() {
        "next" => true,
        "previous" => false,
        _ => return None,
    };
    let match_case = match values.get("match")?.as_str() {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let find_next = match values.get("next")?.as_str() {
        "0" => false,
        "1" => true,
        _ => return None,
    };

    Some(FindAction::Search {
        text,
        forward,
        match_case,
        find_next,
    })
}

fn parse_site_data_action(url: &str) -> Option<String> {
    let encoded = url.strip_prefix("https://session-browser.invalid/site-data/clear/")?;
    if encoded.is_empty() || encoded.contains('/') {
        return None;
    }
    let origin = decode_hex(encoded)?;
    session_browser_core::permissions::canonical_origin(&origin)
}

const CLEAR_SITE_STORAGE_SCRIPT: &str = r#"
(async () => {
  const tasks = [];
  try { localStorage.clear(); } catch (_) {}
  try { sessionStorage.clear(); } catch (_) {}

  try {
    if (window.caches) {
      const cacheNames = await caches.keys();
      tasks.push(...cacheNames.map(name => caches.delete(name)));
    }
  } catch (_) {}

  try {
    if (navigator.serviceWorker) {
      const registrations = await navigator.serviceWorker.getRegistrations();
      tasks.push(...registrations.map(registration => registration.unregister()));
    }
  } catch (_) {}

  try {
    if (indexedDB.databases) {
      const databases = await indexedDB.databases();
      tasks.push(...databases.map(database => new Promise(resolve => {
        if (!database.name) { resolve(false); return; }
        const request = indexedDB.deleteDatabase(database.name);
        request.onsuccess = request.onerror = request.onblocked = () => resolve(true);
      })));
    }
  } catch (_) {}

  await Promise.allSettled(tasks);
  let notice = document.getElementById("__session_browser_site_data_notice");
  if (!notice) {
    notice = document.createElement("div");
    notice.id = "__session_browser_site_data_notice";
    notice.style.cssText = "position:fixed;z-index:2147483647;bottom:18px;left:50%;transform:translateX(-50%);padding:12px 16px;border:1px solid #66748f;border-radius:10px;background:#171b25;color:#fff;font:13px Segoe UI,sans-serif;box-shadow:0 6px 24px rgba(0,0,0,.35)";
    document.documentElement.appendChild(notice);
  }
  notice.textContent = "Данные сайта удалены. Перезагрузите страницу для повторного входа.";
})();
"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DownloadAction {
    Open,
    Reveal,
    Pause,
    Resume,
    Cancel,
}

fn parse_download_action(url: &str) -> Option<(&str, DownloadAction)> {
    let action = url.strip_prefix(DOWNLOAD_ACTION_PREFIX)?;
    let (kind, id) = action.split_once('/')?;
    if id.is_empty()
        || id.contains('/')
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    let action = match kind {
        "open" => DownloadAction::Open,
        "reveal" => DownloadAction::Reveal,
        "pause" => DownloadAction::Pause,
        "resume" => DownloadAction::Resume,
        "cancel" => DownloadAction::Cancel,
        _ => return None,
    };
    Some((id, action))
}

fn apply_download_control(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    inner: &Arc<Mutex<SessionHandler>>,
    tab_id: &str,
    download_id: &str,
    action: DownloadAction,
) -> Result<String, Box<dyn Error>> {
    let control = match action {
        DownloadAction::Pause => super::download::DownloadControlAction::Pause,
        DownloadAction::Resume => super::download::DownloadControlAction::Resume,
        DownloadAction::Cancel => super::download::DownloadControlAction::Cancel,
        DownloadAction::Open | DownloadAction::Reveal => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "download action does not change transfer state",
            ).into());
        }
    };

    {
        let guard = session_context
            .lock()
            .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
        let context = guard
            .as_ref()
            .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
        if context.is_anonymous_tab(tab_id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "anonymous tabs cannot control regular-profile downloads",
            ).into());
        }
    }

    let callback = {
        let guard = inner
            .lock()
            .map_err(|_| std::io::Error::other("download manager is unavailable"))?;
        guard.download_callback(download_id).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "active download callback is no longer available",
            )
        })?
    };

    let expected_status = match control {
        super::download::DownloadControlAction::Pause => {
            callback.pause();
            DownloadStatus::Paused
        }
        super::download::DownloadControlAction::Resume => {
            callback.resume();
            DownloadStatus::InProgress
        }
        super::download::DownloadControlAction::Cancel => {
            callback.cancel();
            DownloadStatus::Cancelled
        }
    };

    let mut guard = session_context
        .lock()
        .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
    let context = guard
        .as_mut()
        .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
    context.set_download_status(download_id, expected_status)?;
    Ok(resources::downloads_page_url(
        context.library().downloads.as_slice(),
        true,
    ))
}

fn open_download_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    download_id: &str,
    reveal: bool,
) -> Result<(), Box<dyn Error>> {
    let record = {
        let context_guard = session_context
            .lock()
            .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
        let context = context_guard
            .as_ref()
            .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
        if context.is_anonymous_tab(tab_id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "anonymous tabs cannot access regular-profile downloads",
            ).into());
        }
        context
            .library()
            .downloads
            .as_slice()
            .iter()
            .find(|record| record.id == download_id && record.status == DownloadStatus::Completed)
            .cloned()
            .ok_or_else(|| std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "completed download record was not found",
            ))?
    };

    let downloads_dir = fs::canonicalize(application_data_dir()?.join("Downloads"))?;
    if sanitize_download_file_name(&record.file_name) != record.file_name {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "download file name failed validation",
        ).into());
    }
    let file_path = downloads_dir.join(&record.file_name);
    let metadata = fs::symlink_metadata(&file_path)?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "download destination is not a regular file",
        ).into());
    }
    let file_path = fs::canonicalize(file_path)?;
    if !file_path.starts_with(&downloads_dir) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "download destination escaped the download directory",
        ).into());
    }

    launch_file_action(&file_path, reveal)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn launch_file_action(file_path: &Path, reveal: bool) -> std::io::Result<()> {
    let mut command = Command::new("explorer.exe");
    if reveal {
        command.arg(format!("/select,{}", file_path.display()));
    } else {
        command.arg(file_path);
    }
    command.spawn().map(|_| ())
}

#[cfg(target_os = "macos")]
fn launch_file_action(file_path: &Path, reveal: bool) -> std::io::Result<()> {
    let mut command = Command::new("open");
    if reveal {
        command.arg("-R");
    }
    command.arg(file_path).spawn().map(|_| ())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch_file_action(file_path: &Path, reveal: bool) -> std::io::Result<()> {
    let target: &Path = if reveal {
        file_path.parent().unwrap_or_else(|| Path::new("."))
    } else {
        file_path
    };
    Command::new("xdg-open").arg(target).spawn().map(|_| ())
}

#[cfg(test)]
mod download_action_tests {
    use super::*;

    #[test]
    fn only_registered_internal_pages_can_issue_library_mutations() {
        let pages = HashSet::from([
            "data:text/html;base64,downloads-page".to_owned(),
            "data:text/html;base64,history-page".to_owned(),
        ]);
        assert!(is_authorized_action_source(
            "data:text/html;base64,history-page",
            true,
            true,
            &pages,
        ));
        assert!(!is_authorized_action_source(
            "https://evil.example/",
            true,
            true,
            &pages,
        ));
        assert!(!is_authorized_action_source(
            "data:text/html;base64,history-page",
            false,
            true,
            &pages,
        ));
        assert!(!is_authorized_action_source(
            "data:text/html;base64,history-page",
            true,
            false,
            &pages,
        ));
    }

    #[test]
    fn library_action_routes_are_scoped_and_reject_malformed_values() {
        assert!(matches!(
            parse_library_action("https://session-browser.invalid/history/clear/week"),
            Some(LibraryAction::ClearHistory(HistoryClearScope::Week))
        ));
        assert_eq!(
            parse_library_action("https://session-browser.invalid/bookmarks/remove/bookmark_one"),
            Some(LibraryAction::RemoveBookmark("bookmark_one".into()))
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/bookmarks/add?url=https%3A%2F%2Fexample.com%2F&title=Example+page&folder=Work"),
            Some(LibraryAction::AddBookmark {
                url: "https://example.com/".into(),
                title: "Example page".into(),
                folder: Some("Work".into()),
            })
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/bookmarks/update?id=bookmark_one&title=New+title&folder=Research"),
            Some(LibraryAction::UpdateBookmark {
                id: "bookmark_one".into(),
                title: "New title".into(),
                folder: Some("Research".into()),
            })
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/bookmarks/move/bookmark_one/down"),
            Some(LibraryAction::MoveBookmark {
                id: "bookmark_one".into(),
                direction: BookmarkMoveDirection::Down,
            })
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/accounts/add?name=Work&username=user%40example.test"),
            Some(LibraryAction::AddAccount {
                name: "Work".into(),
                username: "user@example.test".into(),
            })
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/accounts/update?id=account_personal&name=Private&username=me%40example.test"),
            Some(LibraryAction::UpdateAccount {
                id: "account_personal".into(),
                name: "Private".into(),
                username: "me@example.test".into(),
            })
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/accounts/remove/account_personal"),
            Some(LibraryAction::RemoveAccount("account_personal".into()))
        );
        for invalid in [
            "https://session-browser.invalid/accounts/add?name=&username=user%40example.test",
            "https://session-browser.invalid/accounts/add?name=Work&username=bad&extra=value",
            "https://session-browser.invalid/accounts/update?id=../state&name=Work&username=user",
            "https://session-browser.invalid/accounts/remove/../../state",
        ] {
            assert!(parse_library_action(invalid).is_none());
        }
        for invalid in [
            "https://session-browser.invalid/bookmarks/add?url=javascript%3Aalert(1)&title=X&folder=",
            "https://session-browser.invalid/bookmarks/add?url=https%3A%2F%2Fexample.com&title=One&title=Two&folder=",
            "https://session-browser.invalid/bookmarks/update?id=../state&title=X&folder=",
            "https://session-browser.invalid/bookmarks/move/bookmark_one/sideways",
        ] {
            assert!(parse_library_action(invalid).is_none());
        }
        assert_eq!(
            parse_library_action("https://session-browser.invalid/history/remove/68747470733a2f2f6578616d706c652e636f6d"),
            Some(LibraryAction::RemoveHistory("https://example.com".into()))
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/downloads/remove/download_123"),
            Some(LibraryAction::RemoveDownload("download_123".into()))
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/downloads/clear/finished"),
            Some(LibraryAction::ClearFinishedDownloads)
        );
        for invalid in [
            "https://session-browser.invalid/history/clear/yesterday",
            "https://session-browser.invalid/history/remove/xyz",
            "https://session-browser.invalid/bookmarks/remove/../state",
            "https://session-browser.invalid/history/clear/all/extra",
            "https://other.invalid/history/clear/all",
        ] {
            assert!(parse_library_action(invalid).is_none());
        }
    }

    #[test]
    fn group_routes_validate_create_rename_color_close_and_open() {
        assert_eq!(
            parse_group_action("https://session-browser.invalid/groups/create?name=Work&kind=normal&domain="),
            Some(GroupAction::Create { name: "Work".into(), kind: GroupKind::NormalBrowser, domain: None })
        );
        assert_eq!(
            parse_group_action("https://session-browser.invalid/groups/create?name=Chat&kind=isolated&domain=chat.example"),
            Some(GroupAction::Create { name: "Chat".into(), kind: GroupKind::Isolated, domain: Some("chat.example".into()) })
        );
        assert_eq!(
            parse_group_action("https://session-browser.invalid/groups/rename?id=group_main&name=Personal"),
            Some(GroupAction::Rename { id: "group_main".into(), name: "Personal".into() })
        );
        assert_eq!(
            parse_group_action("https://session-browser.invalid/groups/color/group_main/8999f7"),
            Some(GroupAction::SetColor { id: "group_main".into(), color: Some("#8999f7".into()) })
        );
        assert_eq!(
            parse_group_action("https://session-browser.invalid/groups/permission/group_main/notifications/allow"),
            Some(GroupAction::SetPermissionDefault {
                id: "group_main".into(),
                permission: PermissionName::Notifications,
                value: PermissionDefault::Allow,
            })
        );
        assert_eq!(
            parse_group_action("https://session-browser.invalid/groups/permission/group_main/media-audio/ask"),
            Some(GroupAction::SetPermissionDefault {
                id: "group_main".into(),
                permission: PermissionName::MediaAudio,
                value: PermissionDefault::Ask,
            })
        );
        assert_eq!(parse_group_action("https://session-browser.invalid/groups/open/group_main"),
            Some(GroupAction::Open("group_main".into())));
        for invalid in [
            "https://session-browser.invalid/groups/create?name=&kind=normal&domain=",
            "https://session-browser.invalid/groups/create?name=Chat&kind=isolated&domain=",
            "https://session-browser.invalid/groups/create?name=Work&kind=normal&domain=example.com",
            "https://session-browser.invalid/groups/rename?id=../state&name=Work",
            "https://session-browser.invalid/groups/color/group_main/red",
            "https://session-browser.invalid/groups/permission/group_main/notifications/grant",
            "https://session-browser.invalid/groups/permission/group_main/unknown/allow",
            "https://session-browser.invalid/groups/permission/../state/notifications/deny",
            "https://evil.invalid/groups/open/group_main",
        ] {
            assert!(parse_group_action(invalid).is_none());
        }
    }

    #[test]
    fn settings_routes_accept_only_known_fields_and_safe_values() {
        #[cfg(target_os = "windows")]
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/check-updates"),
            Some(SettingsAction::CheckUpdatesNow)
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/theme/light"),
            Some(SettingsAction::Theme(Theme::Light))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/language/en"),
            Some(SettingsAction::Language("en".to_owned()))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/accent/5dbb9b"),
            Some(SettingsAction::AccentColor("#5dbb9b".to_owned()))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/permission-default/notifications-allow"),
            Some(SettingsAction::PermissionDefault(
                PermissionName::Notifications,
                PermissionDefault::Allow,
            ))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/permission-default/media-audio-deny"),
            Some(SettingsAction::PermissionDefault(
                PermissionName::MediaAudio,
                PermissionDefault::Deny,
            ))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/search-provider/duckduckgo"),
            Some(SettingsAction::SearchProvider(SearchProvider::DuckDuckGo))
        );
        assert!(parse_settings_action(
            "https://session-browser.invalid/settings/set/permission-default/notifications-grant"
        ).is_none());
        assert!(parse_settings_action(
            "https://session-browser.invalid/settings/set/permission-default/unknown-allow"
        ).is_none());
        assert!(parse_settings_action(
            "https://session-browser.invalid/settings/set/search-provider/evil"
        ).is_none());
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/sidebar/0"),
            Some(SettingsAction::Boolean(SettingsBoolean::Sidebar, false))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/calendar/1"),
            Some(SettingsAction::Boolean(SettingsBoolean::Calendar, true))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/calendar/2"),
            None
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/auto-suspend-minutes/30"),
            Some(SettingsAction::AutoSuspendMinutes(30))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/side-panel-width/680"),
            Some(SettingsAction::SidePanelWidth(680))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/split-ratio/0_6"),
            Some(SettingsAction::SplitRatio(0.6))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/zoom/1_25"),
            Some(SettingsAction::Zoom(1.25))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/zoom/9_0"),
            None
        );

        for invalid in [
            "https://session-browser.invalid/settings/set/theme/system/extra",
            "https://session-browser.invalid/settings/set/language/fr",
            "https://session-browser.invalid/settings/set/accent/zzzzzz",
            "https://session-browser.invalid/settings/set/sidebar/yes",
            "https://session-browser.invalid/settings/set/auto-suspend-minutes/1",
            "https://session-browser.invalid/settings/set/side-panel-width/9999",
            "https://session-browser.invalid/settings/set/split-ratio/NaN",
            "https://session-browser.invalid/settings/set/zoom/4_0",
            "https://evil.invalid/settings/set/theme/dark",
        ] {
            assert!(parse_settings_action(invalid).is_none());
        }
    }

    #[test]
    fn find_actions_validate_page_origin_route_parameters_and_search_text() {
        assert_eq!(
            parse_find_action("https://session-browser.invalid/find/hello%20world?direction=next&match=0&next=0"),
            Some(FindAction::Search {
                text: "hello world".into(),
                forward: true,
                match_case: false,
                find_next: false,
            })
        );
        assert_eq!(
            parse_find_action("https://session-browser.invalid/find/caf%C3%A9?direction=previous&match=1&next=1"),
            Some(FindAction::Search {
                text: "café".into(),
                forward: false,
                match_case: true,
                find_next: true,
            })
        );
        assert_eq!(
            parse_find_action("https://session-browser.invalid/find/close"),
            Some(FindAction::Close)
        );
        for invalid in [
            "https://evil.invalid/find/query?direction=next&match=0&next=0",
            "https://session-browser.invalid/find/%00?direction=next&match=0&next=0",
            "https://session-browser.invalid/find/query?direction=sideways&match=0&next=0",
            "https://session-browser.invalid/find/query?direction=next&match=yes&next=0",
            "https://session-browser.invalid/find/query?direction=next&match=0&next=no",
            "https://session-browser.invalid/find/?direction=next&match=0&next=0",
            "https://session-browser.invalid/find/query?direction=next&match=0",
        ] {
            assert!(parse_find_action(invalid).is_none());
        }
    }

    #[test]
    fn site_data_action_accepts_only_hex_encoded_canonical_web_origins() {
        let encoded = "https://example.com".as_bytes().iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(
            parse_site_data_action(&format!(
                "https://session-browser.invalid/site-data/clear/{encoded}"
            )),
            Some("https://example.com".into())
        );
        let invalid = "https://example.com/path".as_bytes().iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert!(parse_site_data_action(&format!(
            "https://session-browser.invalid/site-data/clear/{invalid}"
        )).is_none());
        assert!(parse_site_data_action(
            "https://session-browser.invalid/site-data/clear/not-hex"
        ).is_none());
        assert!(parse_site_data_action(
            "https://evil.invalid/site-data/clear/68747470733a2f2f6578616d706c652e636f6d"
        ).is_none());
    }

    #[test]
    fn download_control_routes_accept_only_pause_resume_and_cancel() {
        for (kind, expected) in [
            ("pause", DownloadAction::Pause),
            ("resume", DownloadAction::Resume),
            ("cancel", DownloadAction::Cancel),
            ("open", DownloadAction::Open),
            ("reveal", DownloadAction::Reveal),
        ] {
            assert_eq!(
                parse_download_action(&format!(
                    "https://session-browser.invalid/downloads/{kind}/cef_record_1"
                )),
                Some(("cef_record_1", expected))
            );
        }
        for invalid in [
            "https://session-browser.invalid/downloads/pause/",
            "https://session-browser.invalid/downloads/resume/../state",
            "https://session-browser.invalid/downloads/cancel/id/extra",
            "https://session-browser.invalid/downloads/delete/cef_record_1",
        ] {
            assert!(parse_download_action(invalid).is_none());
        }
    }

    #[test]
    fn site_permission_action_routes_are_canonical_and_allowlisted() {
        let origin = "https://example.com";
        let encoded = origin.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        assert_eq!(
            parse_site_permission_action(&format!(
                "https://session-browser.invalid/permissions/set/notifications/allow/{encoded}"
            )),
            Some(SitePermissionAction::Set {
                permission: PermissionName::Notifications,
                decision: PermissionDecision::Allow,
                origin: origin.to_owned(),
            })
        );
        assert_eq!(
            parse_site_permission_action(&format!(
                "https://session-browser.invalid/permissions/reset/media-audio/{encoded}"
            )),
            Some(SitePermissionAction::Reset {
                permission: PermissionName::MediaAudio,
                origin: origin.to_owned(),
            })
        );
        for invalid in [
            format!("https://session-browser.invalid/permissions/set/notifications/maybe/{encoded}"),
            format!("https://session-browser.invalid/permissions/set/display-capture/allow/{encoded}"),
            format!("https://session-browser.invalid/permissions/reset/notifications/{encoded}/extra"),
            format!("https://session-browser.invalid/permissions/set/notifications/allow/{encoded}?q=1"),
            "https://session-browser.invalid/permissions/set/notifications/allow/2e2e".to_owned(),
        ] {
            assert_eq!(parse_site_permission_action(&invalid), None);
        }
    }

    #[test]
    fn download_action_routes_require_a_valid_kind_and_record_id() {
        assert_eq!(
            parse_download_action("https://session-browser.invalid/downloads/open/download_123"),
            Some(("download_123", DownloadAction::Open))
        );
        assert_eq!(
            parse_download_action("https://session-browser.invalid/downloads/reveal/download_123"),
            Some(("download_123", DownloadAction::Reveal))
        );
        for invalid in [
            "https://session-browser.invalid/downloads/delete/download_123",
            "https://session-browser.invalid/downloads/open/../secret",
            "https://session-browser.invalid/downloads/open/",
            "https://other.invalid/downloads/open/download_123",
            "https://session-browser.invalid/downloads/open/download_123?query=1",
        ] {
            assert_eq!(parse_download_action(invalid), None);
        }
    }
}


#[derive(Clone, Debug, Eq, PartialEq)]
enum SitePermissionAction {
    Set {
        permission: PermissionName,
        decision: PermissionDecision,
        origin: String,
    },
    Reset {
        permission: PermissionName,
        origin: String,
    },
}

fn parse_site_permission_action(url: &str) -> Option<SitePermissionAction> {
    let path = url.strip_prefix("https://session-browser.invalid/permissions/")?;
    let mut parts = path.split('/');
    let action = parts.next()?;
    let permission = PermissionName::from_slug(parts.next()?)?;
    if !crate::shared::sessions::context::SITE_PERMISSION_NAMES.contains(&permission) {
        return None;
    }
    let origin_hex = match action {
        "set" => {
            let decision = match parts.next()? {
                "allow" => PermissionDecision::Allow,
                "deny" => PermissionDecision::Deny,
                _ => return None,
            };
            let encoded = parts.next()?;
            if parts.next().is_some() || encoded.contains(['?', '#']) {
                return None;
            }
            let origin = decode_hex(encoded)?;
            if canonical_origin(&origin).as_deref() != Some(origin.as_str()) {
                return None;
            }
            return Some(SitePermissionAction::Set {
                permission,
                decision,
                origin,
            });
        }
        "reset" => {
            let encoded = parts.next()?;
            if parts.next().is_some() || encoded.contains(['?', '#']) {
                return None;
            }
            encoded
        }
        _ => return None,
    };
    let origin = decode_hex(origin_hex)?;
    if canonical_origin(&origin).as_deref() != Some(origin.as_str()) {
        return None;
    }
    Some(SitePermissionAction::Reset { permission, origin })
}

fn apply_site_permission_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    action: SitePermissionAction,
) -> Result<String, Box<dyn Error>> {
    let mut guard = session_context
        .lock()
        .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
    let context = guard
        .as_mut()
        .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;

    let origin = match action {
        SitePermissionAction::Set { permission, decision, origin } => {
            context.set_site_permission(tab_id, &origin, permission, decision)?;
            origin
        }
        SitePermissionAction::Reset { permission, origin } => {
            context.clear_site_permission(tab_id, &origin, permission)?;
            origin
        }
    };
    let permissions = context.site_permissions(tab_id, &origin);
    let can_edit = !context.is_anonymous_tab(tab_id);
    let inherited_defaults = crate::shared::sessions::context::SITE_PERMISSION_NAMES
        .iter()
        .copied()
        .map(|permission| {
            let value = if can_edit {
                context.permission_default(tab_id, permission)
            } else {
                PermissionDefault::Ask
            };
            (permission, value)
        })
        .collect::<Vec<_>>();
    Ok(resources::site_permissions_page_url(
        &origin,
        &permissions,
        &inherited_defaults,
        can_edit,
    ))
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum GroupAction {
    Create { name: String, kind: GroupKind, domain: Option<String> },
    Rename { id: String, name: String },
    SetColor { id: String, color: Option<String> },
    SetPermissionDefault {
        id: String,
        permission: PermissionName,
        value: PermissionDefault,
    },
    Close(String),
    Open(String),
}

fn valid_group_id(value: &str) -> bool {
    value.starts_with("group_")
        && value.len() <= 96
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn parse_group_action(url: &str) -> Option<GroupAction> {
    const ORIGIN: &str = "https://session-browser.invalid/";
    if let Some(query) = url.strip_prefix(&format!("{ORIGIN}groups/create?")) {
        let values = parse_form_query(query, &["name", "kind", "domain"])?;
        let name = values.get("name")?.trim().to_owned();
        if name.is_empty() || name.chars().count() > 64 {
            return None;
        }
        let kind = match values.get("kind")?.as_str() {
            "normal" => GroupKind::NormalBrowser,
            "isolated" => GroupKind::Isolated,
            _ => return None,
        };
        let raw_domain = values.get("domain")?.trim();
        let domain = if raw_domain.is_empty() { None } else { Some(raw_domain.to_owned()) };
        if (kind == GroupKind::Isolated) != domain.is_some() {
            return None;
        }
        return Some(GroupAction::Create { name, kind, domain });
    }
    if let Some(query) = url.strip_prefix(&format!("{ORIGIN}groups/rename?")) {
        let values = parse_form_query(query, &["id", "name"])?;
        let id = values.get("id")?.clone();
        let name = values.get("name")?.trim().to_owned();
        if !valid_group_id(&id) || name.is_empty() || name.chars().count() > 64 {
            return None;
        }
        return Some(GroupAction::Rename { id, name });
    }
    if let Some(path) = url.strip_prefix(&format!("{ORIGIN}groups/color/")) {
        let mut parts = path.split('/');
        let id = parts.next()?;
        let raw = parts.next()?;
        if parts.next().is_some() || !valid_group_id(id) {
            return None;
        }
        let color = if raw == "clear" {
            None
        } else if raw.len() == 6 && raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            Some(format!("#{raw}"))
        } else {
            return None;
        };
        return Some(GroupAction::SetColor { id: id.to_owned(), color });
    }
    if let Some(path) = url.strip_prefix(&format!("{ORIGIN}groups/permission/")) {
        let mut parts = path.split('/');
        let id = parts.next()?;
        let permission = PermissionName::from_slug(parts.next()?)?;
        let value = PermissionDefault::from_slug(parts.next()?)?;
        if parts.next().is_some()
            || !valid_group_id(id)
            || !crate::shared::sessions::context::SITE_PERMISSION_NAMES.contains(&permission)
        {
            return None;
        }
        return Some(GroupAction::SetPermissionDefault {
            id: id.to_owned(),
            permission,
            value,
        });
    }
    if let Some(id) = url.strip_prefix(&format!("{ORIGIN}groups/close/")) {
        return valid_group_id(id).then(|| GroupAction::Close(id.to_owned()));
    }
    if let Some(id) = url.strip_prefix(&format!("{ORIGIN}groups/open/")) {
        return valid_group_id(id).then(|| GroupAction::Open(id.to_owned()));
    }
    None
}

fn apply_group_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    action: GroupAction,
) -> Result<String, Box<dyn Error>> {
    let mut guard = session_context.lock()
        .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
    let context = guard.as_mut()
        .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
    if context.is_anonymous_tab(tab_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "anonymous tabs cannot modify workspace groups",
        ).into());
    }
    match action {
        GroupAction::Create { name, kind, domain } => {
            context.create_named_group(kind, domain, &name, None)?;
        }
        GroupAction::Rename { id, name } => context.rename_group(&id, &name)?,
        GroupAction::SetColor { id, color } => context.set_group_color(&id, color.as_deref())?,
        GroupAction::SetPermissionDefault { id, permission, value } => {
            context.set_group_permission_default(&id, permission, value)?;
        }
        GroupAction::Close(id) => context.close_group(&id)?,
        GroupAction::Open(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "group opening is handled by the browser adapter",
            ).into());
        }
    }
    Ok(resources::groups_page_url(context.workspace().groups(), true))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SettingsBoolean {
    Sidebar,
    Player,
    Widgets,
    BookmarksBar,
    Clock,
    ClockSeconds,
    Calendar,
    Battery,
    PasswordSavePrompt,
    KeepSignedIn,
    OpenStartPage,
    CheckUpdates,
    AutoSuspend,
}

#[derive(Clone, Debug, PartialEq)]
enum SettingsAction {
    Theme(Theme),
    Language(String),
    AccentColor(String),
    SearchProvider(SearchProvider),
    Boolean(SettingsBoolean, bool),
    AutoSuspendMinutes(u16),
    SidePanelWidth(u16),
    SplitRatio(f32),
    Zoom(f32),
    WeatherCity(String),
    PermissionDefault(PermissionName, PermissionDefault),
    #[cfg(target_os = "windows")]
    CheckUpdatesNow,
}

fn parse_settings_action(url: &str) -> Option<SettingsAction> {
    #[cfg(target_os = "windows")]
    if url == "https://session-browser.invalid/settings/check-updates" {
        return Some(SettingsAction::CheckUpdatesNow);
    }
    let path = url.strip_prefix("https://session-browser.invalid/settings/")?;
    let mut parts = path.split('/');
    if parts.next()? != "set" {
        return None;
    }
    let field = parts.next()?;
    let value = parts.next()?;
    if parts.next().is_some() || value.is_empty() || value.contains(['?', '#']) {
        return None;
    }

    match field {
        "theme" => match value {
            "dark" => Some(SettingsAction::Theme(Theme::Dark)),
            "light" => Some(SettingsAction::Theme(Theme::Light)),
            "system" => Some(SettingsAction::Theme(Theme::System)),
            _ => None,
        },
        "language" if matches!(value, "ru" | "en") => {
            Some(SettingsAction::Language(value.to_owned()))
        }
        "accent" => {
            if value.len() != 6 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            Some(SettingsAction::AccentColor(format!("#{value}")))
        }
        "search-provider" => SearchProvider::from_slug(value)
            .map(SettingsAction::SearchProvider),
        "sidebar" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::Sidebar, enabled)),
        "player" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::Player, enabled)),
        "widgets" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::Widgets, enabled)),
        "bookmarks-bar" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::BookmarksBar, enabled)),
        "clock" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::Clock, enabled)),
        "clock-seconds" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::ClockSeconds, enabled)),
        "calendar" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::Calendar, enabled)),
        "weather-city" => {
            if value == "clear" {
                Some(SettingsAction::WeatherCity(String::new()))
            } else {
                decode_weather_city(value).map(SettingsAction::WeatherCity)
            }
        }
        "password-save-prompt" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::PasswordSavePrompt, enabled)),
        "battery" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::Battery, enabled)),
        "keep-signed-in" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::KeepSignedIn, enabled)),
        "open-start-page" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::OpenStartPage, enabled)),
        "check-updates" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::CheckUpdates, enabled)),
        "auto-suspend" => parse_bool(value).map(|enabled| SettingsAction::Boolean(SettingsBoolean::AutoSuspend, enabled)),
        "auto-suspend-minutes" => match value.parse::<u16>().ok()? {
            minutes @ (5 | 15 | 30 | 60 | 120) => Some(SettingsAction::AutoSuspendMinutes(minutes)),
            _ => None,
        },
        "side-panel-width" => match value.parse::<u16>().ok()? {
            width @ (280 | 320 | 380 | 460 | 560 | 680) => Some(SettingsAction::SidePanelWidth(width)),
            _ => None,
        },
        "split-ratio" => match value {
            "0_4" => Some(SettingsAction::SplitRatio(0.4)),
            "0_5" => Some(SettingsAction::SplitRatio(0.5)),
            "0_6" => Some(SettingsAction::SplitRatio(0.6)),
            _ => None,
        },
        "permission-default" => {
            let (permission_slug, default_slug) = [
                ("-ask", "ask"),
                ("-allow", "allow"),
                ("-deny", "deny"),
            ]
            .iter()
            .find_map(|(suffix, default)| value.strip_suffix(suffix).map(|permission| (permission, *default)))?;
            let permission = PermissionName::from_slug(permission_slug)?;
            if !crate::shared::sessions::context::SITE_PERMISSION_NAMES.contains(&permission) {
                return None;
            }
            PermissionDefault::from_slug(default_slug)
                .map(|value| SettingsAction::PermissionDefault(permission, value))
        }
        "zoom" => match value {
            "0_5" => Some(SettingsAction::Zoom(0.5)),
            "0_75" => Some(SettingsAction::Zoom(0.75)),
            "0_9" => Some(SettingsAction::Zoom(0.9)),
            "1_0" => Some(SettingsAction::Zoom(1.0)),
            "1_1" => Some(SettingsAction::Zoom(1.1)),
            "1_25" => Some(SettingsAction::Zoom(1.25)),
            "1_5" => Some(SettingsAction::Zoom(1.5)),
            "1_75" => Some(SettingsAction::Zoom(1.75)),
            "2_0" => Some(SettingsAction::Zoom(2.0)),
            _ => None,
        },
        _ => None,
    }
}

fn decode_weather_city(hex: &str) -> Option<String> {
    if hex.is_empty()
        || hex.len() > 640
        || hex.len() % 2 != 0
        || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }

    let bytes = hex
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(pair, 16).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let city = String::from_utf8(bytes).ok()?;
    let city = city.trim();
    if city.is_empty()
        || city.chars().count() > 80
        || city.chars().any(char::is_control)
    {
        return None;
    }
    Some(city.to_owned())
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn apply_settings_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    inner: &Arc<Mutex<SessionHandler>>,
    tab_id: &str,
    action: SettingsAction,
) -> Result<String, Box<dyn Error>> {
    let mut guard = session_context
        .lock()
        .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
    let context = guard
        .as_mut()
        .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
    if context.is_anonymous_tab(tab_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "anonymous tabs cannot modify browser-wide settings",
        ).into());
    }

    let zoom_changed = matches!(&action, SettingsAction::Zoom(_));
    #[cfg(target_os = "windows")]
    let check_updates_now = matches!(&action, SettingsAction::CheckUpdatesNow);
    let settings = context.settings_mut();
    match action {
        SettingsAction::Theme(theme) => settings.theme = theme,
        SettingsAction::Language(language) => settings.language = language,
        SettingsAction::AccentColor(color) => settings.accent_color = color,
        SettingsAction::SearchProvider(provider) => settings.search_provider = provider,
        SettingsAction::Boolean(field, enabled) => match field {
            SettingsBoolean::Sidebar => settings.sidebar_enabled = enabled,
            SettingsBoolean::Player => settings.player_enabled = enabled,
            SettingsBoolean::Widgets => settings.widgets_enabled = enabled,
            SettingsBoolean::BookmarksBar => settings.bookmarks_bar_enabled = enabled,
            SettingsBoolean::Clock => settings.show_clock = enabled,
            SettingsBoolean::ClockSeconds => settings.show_clock_seconds = enabled,
            SettingsBoolean::Calendar => {
                if enabled {
                    settings.hidden_widgets.retain(|name| name != "calendar");
                } else if !settings.hidden_widgets.iter().any(|name| name == "calendar") {
                    settings.hidden_widgets.push("calendar".to_owned());
                }
            }
            SettingsBoolean::Battery => settings.show_battery = enabled,
            SettingsBoolean::PasswordSavePrompt => settings.password_save_prompt_enabled = enabled,
            SettingsBoolean::KeepSignedIn => settings.keep_signed_in = enabled,
            SettingsBoolean::OpenStartPage => settings.open_start_page_on_startup = enabled,
            SettingsBoolean::CheckUpdates => settings.check_updates_on_start = enabled,
            SettingsBoolean::AutoSuspend => settings.auto_suspend_enabled = enabled,
        },
        SettingsAction::AutoSuspendMinutes(minutes) => settings.auto_suspend_minutes = minutes,
        SettingsAction::SidePanelWidth(width) => settings.side_panel_width = width,
        SettingsAction::SplitRatio(ratio) => settings.split_ratio = ratio,
        SettingsAction::Zoom(zoom) => settings.zoom = zoom,
        SettingsAction::WeatherCity(city) => settings.weather_city = city,
        SettingsAction::PermissionDefault(permission, value) => {
            settings.set_permission_default(permission, value);
        }
        #[cfg(target_os = "windows")]
        SettingsAction::CheckUpdatesNow => {}
    }
    let zoom = context.settings().zoom;
    context.save()?;
    let page_url = resources::settings_page_url(context.settings());
    drop(guard);

    if zoom_changed {
        if let Ok(mut inner) = inner.lock() {
            inner.set_global_zoom_ratio(zoom);
        }
    }
    #[cfg(target_os = "windows")]
    if check_updates_now {
        std::thread::Builder::new()
            .name("session-browser-manual-update-check".to_owned())
            .spawn(crate::shared::features::updates::check_for_updates)
            .map_err(|error| {
                std::io::Error::other(format!("could not start update check: {error}"))
            })?;
    }
    Ok(page_url)
}

#[derive(Debug, Eq, PartialEq)]
enum LibraryAction {
    RemoveHistory(String),
    ClearHistory(HistoryClearScope),
    AddBookmark {
        url: String,
        title: String,
        folder: Option<String>,
    },
    UpdateBookmark {
        id: String,
        title: String,
        folder: Option<String>,
    },
    MoveBookmark {
        id: String,
        direction: BookmarkMoveDirection,
    },
    AddAccount {
        name: String,
        username: String,
    },
    UpdateAccount {
        id: String,
        name: String,
        username: String,
    },
    RemoveAccount(String),
    RemoveBookmark(String),
    RemoveDownload(String),
    ClearFinishedDownloads,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BookmarkMoveDirection {
    Up,
    Down,
}

static NEXT_BOOKMARK_ID: AtomicU64 = AtomicU64::new(0);
static NEXT_ACCOUNT_ID: AtomicU64 = AtomicU64::new(0);

fn next_bookmark_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_BOOKMARK_ID.fetch_add(1, Ordering::Relaxed);
    format!("bookmark_{timestamp:x}_{sequence:x}")
}

fn next_account_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_ACCOUNT_ID.fetch_add(1, Ordering::Relaxed);
    format!("account_{timestamp:x}_{sequence:x}")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HistoryClearScope {
    Hour,
    Day,
    Week,
    Month,
    All,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PasswordVaultAction {
    Setup,
    Unlock,
    Lock,
    Save,
    Delete,
    Import,
    ChangeMasterPassword,
    Copy,
}

fn parse_password_autofill_action(url: &str) -> Option<String> {
    let id = url.strip_prefix("https://session-browser.invalid/vault/autofill/")?;
    let suffix = id.strip_prefix("vault_")?;
    if suffix.len() != 24
        || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return None;
    }
    Some(id.to_owned())
}

fn fill_saved_login_in_frame(frame: &mut Frame, username: &str, password: &str) {
    let mut username = serde_json::to_string(username).unwrap_or_else(|_| r#""""#.to_owned());
    let mut password = serde_json::to_string(password).unwrap_or_else(|_| r#""""#.to_owned());
    let mut script = zeroize::Zeroizing::new(format!(r#"
(() => {{
  const host = document.getElementById("__session_browser_autofill_host");
  if (host) host.remove();
  const visible = element => !!element && element.getClientRects().length > 0
    && !element.disabled && !element.readOnly;
  const passwordInput = Array.from(document.querySelectorAll('input[type="password"]'))
    .find(visible);
  if (!passwordInput) {{
    const n = document.createElement("div");
    n.textContent = "На странице не найдена доступная форма пароля.";
    n.style.cssText = "position:fixed;z-index:2147483647;right:18px;top:18px;padding:12px 16px;background:#1c2332;color:#fff;border-radius:10px;font:14px Segoe UI,sans-serif";
    document.documentElement.appendChild(n);
    setTimeout(() => n.remove(), 3500);
    return;
  }}
  const usernameInput = Array.from(document.querySelectorAll(
    'input[autocomplete="username"],input[type="email"],input[name*="user" i],input[id*="user" i],input[name*="email" i],input[id*="email" i],input[name*="login" i],input[id*="login" i]'
  )).find(element => visible(element) && element.type !== "password");
  const setValue = (element, value) => {{
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    setter.call(element, value);
    element.dispatchEvent(new Event("input", {{ bubbles:true }}));
    element.dispatchEvent(new Event("change", {{ bubbles:true }}));
  }};
  if (usernameInput) setValue(usernameInput, {username});
  setValue(passwordInput, {password});
  passwordInput.focus();
  const notice = document.createElement("div");
  notice.textContent = "Данные подставлены. Проверьте форму и отправьте её самостоятельно.";
  notice.style.cssText = "position:fixed;z-index:2147483647;right:18px;top:18px;padding:12px 16px;background:#1c2332;color:#fff;border-radius:10px;font:14px Segoe UI,sans-serif;box-shadow:0 6px 28px #0008";
  document.documentElement.appendChild(notice);
  setTimeout(() => notice.remove(), 4500);
}})();
"#));
    username.zeroize();
    password.zeroize();
    let script_cef = CefString::from(script.as_str());
    let source = CefString::from("https://session-browser.invalid/password-autofill");
    frame.execute_java_script(Some(&script_cef), Some(&source), 0);
    script.zeroize();
}

fn parse_password_candidate_action(url: &str) -> Option<(String, bool)> {
    let path = url.strip_prefix("https://session-browser.invalid/vault/candidate/")?;
    let (token, action) = path.split_once('/')?;
    if token.len() != 48
        || !token.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        || action.contains('/')
        || action.contains('?')
        || action.contains('#')
    {
        return None;
    }
    match action {
        "save" => Some((token.to_owned(), true)),
        "dismiss" => Some((token.to_owned(), false)),
        _ => None,
    }
}

fn parse_password_vault_action(url: &str) -> Option<PasswordVaultAction> {
    match url {
        "https://session-browser.invalid/vault/setup" => Some(PasswordVaultAction::Setup),
        "https://session-browser.invalid/vault/unlock" => Some(PasswordVaultAction::Unlock),
        "https://session-browser.invalid/vault/lock" => Some(PasswordVaultAction::Lock),
        "https://session-browser.invalid/vault/save" => Some(PasswordVaultAction::Save),
        "https://session-browser.invalid/vault/delete" => Some(PasswordVaultAction::Delete),
        "https://session-browser.invalid/vault/import" => Some(PasswordVaultAction::Import),
        "https://session-browser.invalid/vault/change-master-password" => {
            Some(PasswordVaultAction::ChangeMasterPassword)
        }
        "https://session-browser.invalid/vault/copy" => Some(PasswordVaultAction::Copy),
        _ => None,
    }
}

struct SensitiveFormFields(HashMap<String, String>);

impl SensitiveFormFields {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }
}

impl Drop for SensitiveFormFields {
    fn drop(&mut self) {
        for value in self.0.values_mut() {
            value.zeroize();
        }
    }
}

const MAX_PASSWORD_CANDIDATE_BODY: usize = 128 * 1024;

fn capture_submitted_password_candidate(
    request: &Request,
    frame: Option<&Frame>,
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
) {
    let Some(frame) = frame.filter(|frame| frame.is_main() != 0) else {
        return;
    };
    let source_url = CefString::from(&frame.url()).to_string();
    let destination_url = CefString::from(&request.url()).to_string();
    let Some(source_origin) = web_origin(&source_url) else { return; };
    let Some(destination_origin) = web_origin(&destination_url) else { return; };
    if source_origin != destination_origin {
        return;
    }
    let method = CefString::from(&request.method()).to_string();
    if !method.eq_ignore_ascii_case("POST") {
        return;
    }
    let content_type_name = CefString::from("Content-Type");
    let content_type = CefString::from(
        &request.header_by_name(Some(&content_type_name))
    ).to_string().to_ascii_lowercase();
    if !content_type.starts_with("application/x-www-form-urlencoded") {
        return;
    }
    let permitted = session_context.lock().ok().is_some_and(|guard| {
        guard.as_ref().is_some_and(|context| {
            !context.is_anonymous_tab(tab_id)
                && context.settings().password_save_prompt_enabled
                && context.password_vault().status().unlocked
        })
    });
    if !permitted {
        return;
    }
    let Some(mut body) = read_form_post_body(request, MAX_PASSWORD_CANDIDATE_BODY) else {
        return;
    };
    let candidate = parse_submitted_login_form(&body);
    body.zeroize();
    let Some((username, password)) = candidate else { return; };
    let title = Url::parse(&destination_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| source_origin.clone());
    if let Ok(guard) = session_context.lock() {
        if let Some(context) = guard.as_ref() {
            let _ = context.password_vault().remember_password_candidate(
                tab_id, &source_origin, &title, &username, &password,
            );
        }
    }
}

fn web_origin(value: &str) -> Option<String> {
    let parsed = Url::parse(value).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    Some(parsed.origin().ascii_serialization())
}

fn parse_submitted_login_form(body: &str) -> Option<(String, zeroize::Zeroizing<String>)> {
    if body.is_empty() || body.len() > MAX_PASSWORD_CANDIDATE_BODY {
        return None;
    }
    let mut username = None;
    let mut password = None;
    for pair in body.split('&') {
        let (raw_key, raw_value) = pair.split_once('=')?;
        let key = decode_vault_form_component(raw_key, 128, false)?;
        let key = key.to_ascii_lowercase().replace('_', "").replace('-', "");
        let is_username = matches!(
            key.as_str(),
            "username" | "user" | "login" | "email" | "emailaddress" | "identifier"
        );
        let is_password = matches!(
            key.as_str(),
            "password" | "passwd" | "pass" | "currentpassword" | "loginpassword"
        );
        if !is_username && !is_password {
            continue;
        }
        if is_username {
            if username.is_some() {
                return None;
            }
            let value = decode_vault_form_component(raw_value, 254, false)?;
            let value = value.trim().to_owned();
            if value.is_empty() {
                return None;
            }
            username = Some(value);
        } else {
            if password.is_some() {
                return None;
            }
            let value = zeroize::Zeroizing::new(decode_vault_form_component(raw_value, 4096, false)?);
            if value.is_empty() {
                return None;
            }
            password = Some(value);
        }
    }
    Some((username?, password?))
}

fn read_vault_post_body(request: &Request) -> Option<String> {
    read_form_post_body(request, MAX_PASSWORD_CSV_BYTES.saturating_add(64 * 1024))
}

fn read_form_post_body(request: &Request, max_bytes: usize) -> Option<String> {
    let post_data = request.post_data()?;
    if post_data.has_excluded_elements() != 0 || post_data.element_count() != 1 {
        return None;
    }
    let mut elements = Vec::new();
    post_data.elements(Some(&mut elements));
    if elements.len() != 1 {
        return None;
    }
    let element = elements.pop().flatten()?;
    if element.get_type() != PostdataelementType::BYTES {
        return None;
    }
    let byte_count = element.bytes_count();
    if byte_count == 0 || byte_count > max_bytes.saturating_mul(3).saturating_add(64) {
        return None;
    }
    let mut bytes = vec![0u8; byte_count];
    let read = element.bytes(byte_count, bytes.as_mut_ptr());
    if read != byte_count {
        bytes.zeroize();
        return None;
    }
    match String::from_utf8(bytes) {
        Ok(body) => Some(body),
        Err(error) => {
            let mut bytes = error.into_bytes();
            bytes.zeroize();
            None
        }
    }
}

fn parse_vault_form_fields(
    body: &str,
    action: PasswordVaultAction,
) -> Option<SensitiveFormFields> {
    let allowed: &[&str] = match action {
        PasswordVaultAction::Setup => &["master_password", "confirm_password"],
        PasswordVaultAction::Unlock => &["master_password"],
        PasswordVaultAction::Lock => &["confirm"],
        PasswordVaultAction::Save => &["id", "origin", "title", "username", "password"],
        PasswordVaultAction::Delete => &["id"],
        PasswordVaultAction::Import => &["csv"],
        PasswordVaultAction::ChangeMasterPassword => &["new_master_password", "confirm_password"],
        PasswordVaultAction::Copy => &["id"],
    };
    let max_encoded_body = MAX_PASSWORD_CSV_BYTES
        .saturating_mul(3)
        .saturating_add(64 * 1024);
    if body.is_empty() || body.len() > max_encoded_body {
        return None;
    }

    let mut fields = HashMap::new();
    for pair in body.split('&') {
        let Some((raw_key, raw_value)) = pair.split_once('=') else {
            zeroize_form_fields(&mut fields);
            return None;
        };
        let Some(key) = decode_vault_form_component(raw_key, 64, false) else {
            zeroize_form_fields(&mut fields);
            return None;
        };
        let Some(max_value) = allowed.contains(&key.as_str()).then(|| {
            if action == PasswordVaultAction::Import && key == "csv" {
                MAX_PASSWORD_CSV_BYTES
            } else {
                4096
            }
        }) else {
            zeroize_form_fields(&mut fields);
            return None;
        };
        let allow_csv_controls = action == PasswordVaultAction::Import && key == "csv";
        let Some(value) = decode_vault_form_component(raw_value, max_value, allow_csv_controls)
        else {
            zeroize_form_fields(&mut fields);
            return None;
        };
        if fields.insert(key, value).is_some() {
            zeroize_form_fields(&mut fields);
            return None;
        }
    }

    if fields.len() != allowed.len() {
        zeroize_form_fields(&mut fields);
        return None;
    }
    Some(SensitiveFormFields(fields))
}

fn decode_vault_form_component(
    value: &str,
    max_bytes: usize,
    allow_csv_controls: bool,
) -> Option<String> {
    if value.len() > max_bytes.saturating_mul(3).saturating_add(8) {
        return None;
    }
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len().min(max_bytes));
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            b'%' => {
                let Some(high) = bytes.get(index + 1).copied() else {
                    decoded.zeroize();
                    return None;
                };
                let Some(low) = bytes.get(index + 2).copied() else {
                    decoded.zeroize();
                    return None;
                };
                let Some(high) = (high as char).to_digit(16).map(|value| value as u8) else {
                    decoded.zeroize();
                    return None;
                };
                let Some(low) = (low as char).to_digit(16).map(|value| value as u8) else {
                    decoded.zeroize();
                    return None;
                };
                decoded.push((high << 4) | low);
                index += 3;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
        if decoded.len() > max_bytes {
            decoded.zeroize();
            return None;
        }
    }

    let mut decoded = match String::from_utf8(decoded) {
        Ok(value) => value,
        Err(error) => {
            let mut bytes = error.into_bytes();
            bytes.zeroize();
            return None;
        }
    };
    let invalid_control = decoded.chars().any(|character| {
        character.is_control()
            && !(allow_csv_controls && matches!(character, '\r' | '\n' | '\t'))
    });
    if invalid_control {
        decoded.zeroize();
        return None;
    }
    Some(decoded)
}

fn zeroize_form_fields(fields: &mut HashMap<String, String>) {
    for value in fields.values_mut() {
        value.zeroize();
    }
}

fn required_vault_field<'a>(
    fields: &'a SensitiveFormFields,
    name: &str,
) -> Result<&'a str, std::io::Error> {
    fields.get(name).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "password vault form is incomplete")
    })
}

fn password_vault_page_for_tab(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    notice: Option<&str>,
) -> Result<String, Box<dyn Error>> {
    let (status, entries) = {
        let guard = session_context
            .lock()
            .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
        let context = guard
            .as_ref()
            .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
        if context.is_anonymous_tab(tab_id) {
            return Ok(resources::password_vault_page_url(None, &[], notice));
        }
        let vault = context.password_vault();
        let status = vault.status();
        let entries = if status.unlocked {
            vault.entries()?
        } else {
            Vec::new()
        };
        (status, entries)
    };
    Ok(resources::password_vault_page_url(Some(&status), &entries, notice))
}

fn apply_password_vault_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    action: PasswordVaultAction,
    fields: &SensitiveFormFields,
) -> Result<String, Box<dyn Error>> {
    let store = {
        let guard = session_context
            .lock()
            .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
        let context = guard
            .as_ref()
            .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
        if context.is_anonymous_tab(tab_id) {
            return Ok(resources::password_vault_page_url(
                None,
                &[],
                Some("Хранилище паролей недоступно в анонимном режиме."),
            ));
        }
        context.password_vault().clone()
    };

    let notice = match action {
        PasswordVaultAction::Setup => {
            let master = required_vault_field(fields, "master_password")?;
            let confirmation = required_vault_field(fields, "confirm_password")?;
            if master != confirmation {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "master password confirmation does not match",
                ).into());
            }
            store.setup(master)?;
            "Защищённое хранилище создано.".to_owned()
        }
        PasswordVaultAction::Unlock => {
            store.unlock(required_vault_field(fields, "master_password")?)?;
            "Хранилище разблокировано.".to_owned()
        }
        PasswordVaultAction::Lock => {
            if required_vault_field(fields, "confirm")? != "lock" {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "invalid lock confirmation",
                ).into());
            }
            store.lock();
            "Хранилище заблокировано.".to_owned()
        }
        PasswordVaultAction::Save => {
            let id = required_vault_field(fields, "id")?;
            let id = (!id.is_empty()).then_some(id);
            store.save_credential(
                id,
                required_vault_field(fields, "origin")?,
                required_vault_field(fields, "title")?,
                required_vault_field(fields, "username")?,
                Some(required_vault_field(fields, "password")?),
            )?;
            "Учётные данные сохранены.".to_owned()
        }
        PasswordVaultAction::Delete => {
            store.delete_credential(required_vault_field(fields, "id")?)?;
            "Запись удалена.".to_owned()
        }
        PasswordVaultAction::Copy => {
            store.copy_password(required_vault_field(fields, "id")?)?;
            "Пароль скопирован. Буфер обмена будет очищен через 30 секунд или при блокировке хранилища.".to_owned()
        }
        PasswordVaultAction::Import => {
            let report = store.import_csv(required_vault_field(fields, "csv")?)?;
            format!(
                "Импорт завершён: добавлено {}, обновлено {}, пропущено {}.",
                report.added, report.updated, report.skipped
            )
        }
        PasswordVaultAction::ChangeMasterPassword => {
            let master = required_vault_field(fields, "new_master_password")?;
            let confirmation = required_vault_field(fields, "confirm_password")?;
            if master != confirmation {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "master password confirmation does not match",
                ).into());
            }
            store.change_master_password(master)?;
            "Мастер-пароль изменён.".to_owned()
        }
    };

    let status = store.status();
    let entries = if status.unlocked {
        store.entries()?
    } else {
        Vec::new()
    };
    Ok(resources::password_vault_page_url(
        Some(&status),
        &entries,
        Some(&notice),
    ))
}

fn is_authorized_action_source(
    frame_url: &str,
    is_main_frame: bool,
    user_gesture: bool,
    registered_pages: &HashSet<String>,
) -> bool {
    is_main_frame && user_gesture && registered_pages.contains(frame_url)
}

fn parse_form_query(query: &str, allowed_fields: &[&str]) -> Option<HashMap<String, String>> {
    if query.is_empty() || query.len() > 8192 {
        return None;
    }
    let mut values = HashMap::new();
    for pair in query.split('&') {
        let (key, raw_value) = pair.split_once('=')?;
        let key = decode_query_component(key)?;
        let value = decode_query_component(raw_value)?;
        if !allowed_fields.contains(&key.as_str()) || values.insert(key, value).is_some() {
            return None;
        }
    }
    if values.len() != allowed_fields.len() {
        return None;
    }
    Some(values)
}

fn decode_query_component(value: &str) -> Option<String> {
    if value.len() > 4096 {
        return None;
    }
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            b'%' => {
                let high = *bytes.get(index + 1)?;
                let low = *bytes.get(index + 2)?;
                let high = (high as char).to_digit(16)? as u8;
                let low = (low as char).to_digit(16)? as u8;
                decoded.push((high << 4) | low);
                index += 3;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    let decoded = String::from_utf8(decoded).ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    Some(decoded)
}

fn is_bookmark_id(value: &str) -> bool {
    value.starts_with("bookmark_")
        && value.len() <= 96
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn is_account_id(value: &str) -> bool {
    value.starts_with("account_")
        && value.len() <= 80
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn parse_library_action(url: &str) -> Option<LibraryAction> {
    const ORIGIN: &str = "https://session-browser.invalid/";

    if let Some(query) = url.strip_prefix(&format!("{ORIGIN}bookmarks/add?")) {
        let values = parse_form_query(query, &["url", "title", "folder"])?;
        let url = values.get("url")?.trim().to_owned();
        if url.is_empty() || url.len() > 2048 {
            return None;
        }
        session_browser_core::core::security::parse_web_url(&url).ok()?;
        let title = values.get("title").cloned().unwrap_or_default();
        let folder = values.get("folder").cloned().filter(|value| !value.trim().is_empty());
        if title.chars().count() > 300 || folder.as_ref().is_some_and(|value| value.chars().count() > 120) {
            return None;
        }
        return Some(LibraryAction::AddBookmark { url, title, folder });
    }

    if let Some(query) = url.strip_prefix(&format!("{ORIGIN}bookmarks/update?")) {
        let values = parse_form_query(query, &["id", "title", "folder"])?;
        let id = values.get("id")?.clone();
        if !is_bookmark_id(&id) {
            return None;
        }
        let title = values.get("title")?.clone();
        let folder = values.get("folder")?.clone();
        if title.chars().count() > 300 || folder.chars().count() > 120 {
            return None;
        }
        return Some(LibraryAction::UpdateBookmark {
            id,
            title,
            folder: (!folder.trim().is_empty()).then_some(folder),
        });
    }

    if let Some(query) = url.strip_prefix(&format!("{ORIGIN}accounts/add?")) {
        let values = parse_form_query(query, &["name", "username"])?;
        let name = values.get("name")?.trim().to_owned();
        let username = values.get("username")?.trim().to_owned();
        if name.is_empty() || username.is_empty()
            || name.chars().count() > 160 || username.chars().count() > 160
        {
            return None;
        }
        return Some(LibraryAction::AddAccount { name, username });
    }

    if let Some(query) = url.strip_prefix(&format!("{ORIGIN}accounts/update?")) {
        let values = parse_form_query(query, &["id", "name", "username"])?;
        let id = values.get("id")?.clone();
        let name = values.get("name")?.trim().to_owned();
        let username = values.get("username")?.trim().to_owned();
        if !is_account_id(&id) || name.is_empty() || username.is_empty()
            || name.chars().count() > 160 || username.chars().count() > 160
        {
            return None;
        }
        return Some(LibraryAction::UpdateAccount { id, name, username });
    }

    if let Some(path) = url.strip_prefix(&format!("{ORIGIN}accounts/remove/")) {
        if is_account_id(path) {
            return Some(LibraryAction::RemoveAccount(path.to_owned()));
        }
        return None;
    }

    if let Some(path) = url.strip_prefix(&format!("{ORIGIN}bookmarks/move/")) {
        let mut parts = path.split('/');
        let id = parts.next()?;
        let direction = match parts.next()? {
            "up" => BookmarkMoveDirection::Up,
            "down" => BookmarkMoveDirection::Down,
            _ => return None,
        };
        if parts.next().is_some() || !is_bookmark_id(id) {
            return None;
        }
        return Some(LibraryAction::MoveBookmark {
            id: id.to_owned(),
            direction,
        });
    }

    let path = url.strip_prefix("https://session-browser.invalid/")?;
    let mut parts = path.split('/');
    let section = parts.next()?;
    let action = parts.next()?;
    let value = parts.next()?;
    if parts.next().is_some()
        || value.is_empty()
        || value.contains('?')
        || value.contains('#')
    {
        return None;
    }

        match (section, action) {
        ("history", "remove") => {
            let decoded = decode_hex(value)?;
            Some(LibraryAction::RemoveHistory(decoded))
        }
        ("history", "clear") => {
            let scope = match value {
                "hour" => HistoryClearScope::Hour,
                "day" => HistoryClearScope::Day,
                "week" => HistoryClearScope::Week,
                "month" => HistoryClearScope::Month,
                "all" => HistoryClearScope::All,
                _ => return None,
            };
            Some(LibraryAction::ClearHistory(scope))
        }
        ("bookmarks", "remove") => {
            if !is_bookmark_id(value) {
                return None;
            }
            Some(LibraryAction::RemoveBookmark(value.to_owned()))
        }
        ("downloads", "remove") => {
            if !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            {
                return None;
            }
            Some(LibraryAction::RemoveDownload(value.to_owned()))
        }
        ("downloads", "clear") if value == "finished" => {
            Some(LibraryAction::ClearFinishedDownloads)
        }
        _ => None,
    }
}

fn decode_hex(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 8192 || !value.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(value.len() / 2);
    for pair in value.as_bytes().chunks_exact(2) {
        let high = (pair[0] as char).to_digit(16)? as u8;
        let low = (pair[1] as char).to_digit(16)? as u8;
        bytes.push((high << 4) | low);
    }
    String::from_utf8(bytes).ok()
}

fn apply_library_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    action: LibraryAction,
) -> Result<String, Box<dyn Error>> {
    let mut guard = session_context
        .lock()
        .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
    let context = guard
        .as_mut()
        .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;

    match action {
        LibraryAction::RemoveHistory(url) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous history cannot be changed",
                ).into());
            }
            context.remove_history_entry(&url)?;
            Ok(resources::history_page_url(
                context.library().history.as_slice(),
                true,
            ))
        }
        LibraryAction::ClearHistory(scope) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous history cannot be changed",
                ).into());
            }
            match scope {
                HistoryClearScope::All => {
                    context.clear_history()?;
                }
                HistoryClearScope::Hour
                | HistoryClearScope::Day
                | HistoryClearScope::Week
                | HistoryClearScope::Month => {
                    let seconds = match scope {
                        HistoryClearScope::Hour => 60 * 60,
                        HistoryClearScope::Day => 24 * 60 * 60,
                        HistoryClearScope::Week => 7 * 24 * 60 * 60,
                        HistoryClearScope::Month => 30 * 24 * 60 * 60,
                        HistoryClearScope::All => 0,
                    };
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs()
                        .min(i64::MAX as u64) as i64;
                    context.clear_history_since(now.saturating_sub(seconds))?;
                }
            }
            Ok(resources::history_page_url(
                context.library().history.as_slice(),
                true,
            ))
        }
        LibraryAction::AddBookmark { url, title, folder } => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile bookmarks",
                ).into());
            }
            let title = if title.trim().is_empty() {
                url.clone()
            } else {
                title
            };
            context.add_bookmark(session_browser_core::data::Bookmark {
                id: next_bookmark_id(),
                title,
                url,
                folder,
            })?;
            Ok(resources::bookmarks_page_url(
                context.library().bookmarks.as_slice(),
                true,
            ))
        }
        LibraryAction::UpdateBookmark { id, title, folder } => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile bookmarks",
                ).into());
            }
            let existing = context.library().bookmarks.as_slice()
                .iter()
                .find(|bookmark| bookmark.id == id)
                .cloned()
                .ok_or_else(|| std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "bookmark was not found",
                ))?;
            context.update_bookmark(session_browser_core::data::Bookmark {
                id,
                title,
                url: existing.url,
                folder,
            })?;
            Ok(resources::bookmarks_page_url(
                context.library().bookmarks.as_slice(),
                true,
            ))
        }
        LibraryAction::MoveBookmark { id, direction } => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile bookmarks",
                ).into());
            }
            let mut ids = context.library().bookmarks.as_slice()
                .iter()
                .map(|bookmark| bookmark.id.clone())
                .collect::<Vec<_>>();
            let index = ids.iter().position(|bookmark_id| bookmark_id == &id)
                .ok_or_else(|| std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "bookmark was not found",
                ))?;
            let neighbor = match direction {
                BookmarkMoveDirection::Up => index.checked_sub(1),
                BookmarkMoveDirection::Down => (index + 1 < ids.len()).then_some(index + 1),
            };
            if let Some(neighbor) = neighbor {
                ids.swap(index, neighbor);
                context.reorder_bookmarks(&ids)?;
            }
            Ok(resources::bookmarks_page_url(
                context.library().bookmarks.as_slice(),
                true,
            ))
        }
        LibraryAction::AddAccount { name, username } => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify saved account profiles",
                ).into());
            }
            context.add_account(session_browser_core::accounts::Account::new(
                next_account_id(),
                name,
                username,
            ))?;
            Ok(resources::accounts_page_url(context.accounts(), true))
        }
        LibraryAction::UpdateAccount { id, name, username } => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify saved account profiles",
                ).into());
            }
            context.update_account(&id, name, username)?;
            Ok(resources::accounts_page_url(context.accounts(), true))
        }
        LibraryAction::RemoveAccount(id) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify saved account profiles",
                ).into());
            }
            context.remove_account(&id)?;
            Ok(resources::accounts_page_url(context.accounts(), true))
        }
        LibraryAction::RemoveBookmark(id) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile bookmarks",
                ).into());
            }
            context.remove_bookmark(&id)?;
            Ok(resources::bookmarks_page_url(
                context.library().bookmarks.as_slice(),
                true,
            ))
        }
        LibraryAction::RemoveDownload(id) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile downloads",
                ).into());
            }
            context.remove_download_record(&id)?;
            Ok(resources::downloads_page_url(
                context.library().downloads.as_slice(),
                true,
            ))
        }
        LibraryAction::ClearFinishedDownloads => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile downloads",
                ).into());
            }
            context.clear_finished_downloads()?;
            Ok(resources::downloads_page_url(
                context.library().downloads.as_slice(),
                true,
            ))
        }
    }
}


#[cfg(test)]
mod weather_city_route_tests {
    use super::*;

    #[test]
    fn weather_city_route_decodes_utf8_and_supports_explicit_clear() {
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/weather-city/5061726973"),
            Some(SettingsAction::WeatherCity("Paris".to_owned()))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/weather-city/d09cd0bed181d0bad0b2d0b0"),
            Some(SettingsAction::WeatherCity("Москва".to_owned()))
        );
        assert_eq!(
            parse_settings_action("https://session-browser.invalid/settings/set/weather-city/clear"),
            Some(SettingsAction::WeatherCity(String::new()))
        );
    }

    #[test]
    fn weather_city_route_rejects_malformed_or_ambiguous_values() {
        for url in [
            "https://session-browser.invalid/settings/set/weather-city/",
            "https://session-browser.invalid/settings/set/weather-city/5",
            "https://session-browser.invalid/settings/set/weather-city/zz",
            "https://session-browser.invalid/settings/set/weather-city/ff",
            "https://session-browser.invalid/settings/set/weather-city/00",
            "https://session-browser.invalid/settings/set/weather-city/20",
            "https://session-browser.invalid/settings/set/weather-city/5061726973/extra",
            "https://session-browser.invalid/settings/set/weather-city/5061726973?next=https://evil.test/",
            "https://attacker.invalid/settings/set/weather-city/5061726973",
        ] {
            assert_eq!(parse_settings_action(url), None, "accepted unsafe route: {url}");
        }

        let too_long = "61".repeat(321);
        let url = format!("https://session-browser.invalid/settings/set/weather-city/{too_long}");
        assert_eq!(parse_settings_action(&url), None);
    }
}

#[cfg(test)]
mod password_vault_route_tests {
    use super::*;

    #[test]
    fn vault_open_route_is_secret_free_and_exact() {
        assert_eq!(
            parse_password_vault_action("https://session-browser.invalid/vault/open"),
            None
        );
        assert_eq!(
            parse_password_vault_action("https://session-browser.invalid/vault/open?password=secret"),
            None
        );
    }

    #[test]
    fn password_save_prompt_setting_is_persisted_through_exact_toggle_routes() {
        assert_eq!(
            parse_settings_action(
                "https://session-browser.invalid/settings/set/password-save-prompt/0"
            ),
            Some(SettingsAction::Boolean(SettingsBoolean::PasswordSavePrompt, false))
        );
        assert_eq!(
            parse_settings_action(
                "https://session-browser.invalid/settings/set/password-save-prompt/1"
            ),
            Some(SettingsAction::Boolean(SettingsBoolean::PasswordSavePrompt, true))
        );
        assert_eq!(
            parse_settings_action(
                "https://session-browser.invalid/settings/set/password-save-prompt/true"
            ),
            None
        );
    }

    #[test]
    fn submitted_login_form_parser_requires_clear_username_and_password_fields() {
        let (username, password) =
            parse_submitted_login_form("username=alice&password=p%40ss+word").unwrap();
        assert_eq!(username, "alice");
        assert_eq!(password.as_str(), "p@ss word");
        let (username, password) =
            parse_submitted_login_form("email=alice%40example.com&passwd=secret&remember=1").unwrap();
        assert_eq!(username, "alice@example.com");
        assert_eq!(password.as_str(), "secret");
        assert!(parse_submitted_login_form("username=alice&password=one&password=two").is_none());
        assert!(parse_submitted_login_form("username=alice&password=").is_none());
        assert!(parse_submitted_login_form("login=alice&new_password=secret").is_none());
    }

    #[test]
    fn password_autofill_route_requires_a_valid_vault_entry_id() {
        assert_eq!(
            parse_password_autofill_action(
                "https://session-browser.invalid/vault/autofill/vault_0123456789abcdef01234567"
            ),
            Some("vault_0123456789abcdef01234567".to_owned())
        );
        assert_eq!(
            parse_password_autofill_action(
                "https://session-browser.invalid/vault/autofill/vault_0123456789abcdef01234567?password=secret"
            ),
            None
        );
        assert_eq!(
            parse_password_autofill_action(
                "https://session-browser.invalid/vault/autofill/vault_bad"
            ),
            None
        );
    }

    #[test]
    fn password_candidate_action_routes_are_exact_and_one_time() {
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            parse_password_candidate_action(&format!(
                "https://session-browser.invalid/vault/candidate/{token}/save"
            )),
            Some((token.to_owned(), true))
        );
        assert_eq!(
            parse_password_candidate_action(&format!(
                "https://session-browser.invalid/vault/candidate/{token}/dismiss"
            )),
            Some((token.to_owned(), false))
        );
        assert_eq!(
            parse_password_candidate_action(&format!(
                "https://session-browser.invalid/vault/candidate/{token}/save?secret=1"
            )),
            None
        );
    }

    #[test]
    fn password_vault_routes_are_exact_and_do_not_accept_query_parameters() {
        assert_eq!(
            parse_password_vault_action("https://session-browser.invalid/vault/setup"),
            Some(PasswordVaultAction::Setup)
        );
        assert_eq!(
            parse_password_vault_action("https://session-browser.invalid/vault/change-master-password"),
            Some(PasswordVaultAction::ChangeMasterPassword)
        );
        assert_eq!(
            parse_password_vault_action("https://session-browser.invalid/vault/copy"),
            Some(PasswordVaultAction::Copy)
        );
        assert_eq!(
            parse_password_vault_action("https://session-browser.invalid/vault/unlock?password=secret"),
            None
        );
        assert_eq!(
            parse_password_vault_action("https://attacker.invalid/vault/lock"),
            None
        );
    }

    #[test]
    fn vault_form_parser_requires_exact_fields_and_rejects_duplicate_values() {
        let parsed = parse_vault_form_fields(
            "master_password=ten%2Bchars%21&confirm_password=ten%2Bchars%21",
            PasswordVaultAction::Setup,
        ).unwrap();
        assert_eq!(parsed.get("master_password"), Some("ten+chars!"));
        assert_eq!(parsed.get("confirm_password"), Some("ten+chars!"));
        let copy = parse_vault_form_fields(
            "id=vault_0123456789abcdef01234567",
            PasswordVaultAction::Copy,
        ).unwrap();
        assert_eq!(copy.get("id"), Some("vault_0123456789abcdef01234567"));
        assert!(parse_vault_form_fields(
            "id=vault_one&extra=unexpected",
            PasswordVaultAction::Copy,
        ).is_none());

        assert!(parse_vault_form_fields(
            "master_password=one&master_password=two&confirm_password=two",
            PasswordVaultAction::Setup,
        ).is_none());
        assert!(parse_vault_form_fields(
            "master_password=one",
            PasswordVaultAction::Setup,
        ).is_none());
    }

    #[test]
    fn vault_csv_form_parser_preserves_multiline_and_quoted_commas() {
        let body = "csv=name%2Curl%2Cusername%2Cpassword%0D%0A%22Example%2C%20Inc%22%2Chttps%3A%2F%2Fexample.com%2Calice%2Csecret%0D%0A";
        let parsed = parse_vault_form_fields(body, PasswordVaultAction::Import).unwrap();
        assert_eq!(
            parsed.get("csv"),
            Some("name,url,username,password\r\n\"Example, Inc\",https://example.com,alice,secret\r\n")
        );
    }

    #[test]
    fn vault_form_parser_rejects_unsupported_controls_and_oversized_csv() {
        assert!(parse_vault_form_fields(
            "master_password=abc%00def&confirm_password=abc%00def",
            PasswordVaultAction::Setup,
        ).is_none());

        let oversized = format!(
            "csv={}",
            "x".repeat(MAX_PASSWORD_CSV_BYTES.saturating_add(1))
        );
        assert!(parse_vault_form_fields(&oversized, PasswordVaultAction::Import).is_none());
    }
}
