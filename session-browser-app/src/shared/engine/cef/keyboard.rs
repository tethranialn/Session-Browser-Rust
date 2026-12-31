//! CEF keyboard shortcuts that operate on the owning browser tab.
use crate::shared::{
    application::{
        activate_tab_in_window, close_active_tab_in_window, move_active_tab_in_window,
        open_isolated_group_window,
        open_new_browser_window, open_new_tab_in_window, reopen_closed_browser_tab,
        reopen_closed_tab_in_window,
    },
    application::WindowTabState,
    engine::cef::SessionHandler,
    sessions::SessionContext,
    ui::resources,
};
use cef::*;
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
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
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Print,
    Home,
    ShowDownloads,
    ShowHistory,
    ShowBookmarks,
    ShowSettings,
    ShowAccounts,
    ShowGroups,
    ShowPasswordVault,
    AutofillSavedPassword,
    FindInPage,
    ShowSitePermissions,
    OpenDownloadsDirectory,
    ToggleFullscreen,
    OpenDeveloperTools,
    ViewSource,
    NewWindow,
    NewPrivateWindow,
    NewIsolatedGroup,
    NewTab,
    ReopenClosedTab,
    StopLoading,
    CloseWindow,
    CloseAllWindows,
    NextBrowserWindow,
    PreviousBrowserWindow,
    FocusBrowserWindow(u8),
    MoveTabLeft,
    MoveTabRight,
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
        37 if alt => Some(BrowserShortcut::GoBack), // Left
        39 if alt => Some(BrowserShortcut::GoForward), // Right
        82 if primary && shift => Some(BrowserShortcut::ReloadWithoutCache), // Shift+R
        82 if primary => Some(BrowserShortcut::Reload), // R
        116 if shift => Some(BrowserShortcut::ReloadWithoutCache), // Shift+F5
        116 => Some(BrowserShortcut::Reload), // F5
        187 | 107 if primary => Some(BrowserShortcut::ZoomIn), // Plus / numpad +
        189 | 109 if primary => Some(BrowserShortcut::ZoomOut), // Minus / numpad -
        48 | 96 if primary => Some(BrowserShortcut::ZoomReset), // 0 / numpad 0
        78 if primary && shift => Some(BrowserShortcut::NewPrivateWindow), // Ctrl+Shift+N
        71 if primary && shift => Some(BrowserShortcut::NewIsolatedGroup), // Ctrl+Shift+G
        27 if event.modifiers & (MODIFIER_PRIMARY | MODIFIER_ALT | MODIFIER_SHIFT) == 0 => {
            Some(BrowserShortcut::StopLoading)
        } // Escape
        33 if primary && shift => Some(BrowserShortcut::MoveTabLeft), // Ctrl+Shift+PageUp
        34 if primary && shift => Some(BrowserShortcut::MoveTabRight), // Ctrl+Shift+PageDown
        9 if primary && shift => Some(BrowserShortcut::PreviousBrowserWindow), // Ctrl+Shift+Tab
        9 if primary => Some(BrowserShortcut::NextBrowserWindow), // Ctrl+Tab
        49..=57 if primary => Some(BrowserShortcut::FocusBrowserWindow((key - 48) as u8)), // Ctrl+1..9
        97..=105 if primary => Some(BrowserShortcut::FocusBrowserWindow((key - 96) as u8)), // Ctrl+numpad 1..9
        87 if primary && shift => Some(BrowserShortcut::CloseAllWindows), // Ctrl+Shift+W
        87 if primary => Some(BrowserShortcut::CloseWindow), // Ctrl+W
        84 if primary && shift => Some(BrowserShortcut::ReopenClosedTab), // Ctrl+Shift+T
        84 if primary => Some(BrowserShortcut::NewTab), // Ctrl+T
        78 if primary => Some(BrowserShortcut::NewWindow), // Ctrl+N
        70 if primary && shift => Some(BrowserShortcut::AutofillSavedPassword), // Ctrl+Shift+F
        70 if primary => Some(BrowserShortcut::FindInPage), // F
        76 if primary && shift => Some(BrowserShortcut::ShowPasswordVault), // Ctrl+Shift+L
        80 if primary && shift => Some(BrowserShortcut::ShowSitePermissions), // Ctrl+Shift+P
        80 if primary => Some(BrowserShortcut::Print), // P
        73 if primary && shift => Some(BrowserShortcut::OpenDeveloperTools), // Ctrl+Shift+I
        85 if primary => Some(BrowserShortcut::ViewSource), // Ctrl+U
        122 => Some(BrowserShortcut::ToggleFullscreen), // F11
        123 => Some(BrowserShortcut::OpenDeveloperTools), // F12
        36 if alt => Some(BrowserShortcut::Home), // Home
        72 if primary => Some(BrowserShortcut::ShowHistory), // H
        79 if primary && shift => Some(BrowserShortcut::ShowBookmarks), // Shift+O
        188 if primary => Some(BrowserShortcut::ShowSettings), // Ctrl+,
        77 if primary && shift => Some(BrowserShortcut::ShowAccounts), // Ctrl+Shift+M
        65 if primary && shift => Some(BrowserShortcut::ShowGroups), // Ctrl+Shift+A
        74 if primary && shift => Some(BrowserShortcut::OpenDownloadsDirectory), // Shift+J
        74 if primary => Some(BrowserShortcut::ShowDownloads), // J
        _ => None,
    }
}

const FIND_BAR_SCRIPT: &str = r#"
(() => {
  const id = "__session_browser_find_bar";
  let bar = document.getElementById(id);
  if (bar) {
    bar.hidden = false;
    const existing = bar.querySelector("input");
    existing.focus();
    existing.select();
    return;
  }

  bar = document.createElement("section");
  bar.id = id;
  bar.setAttribute("role", "search");
  bar.innerHTML = `
    <style>
      #__session_browser_find_bar {
        all: initial; position: fixed; top: 14px; right: 18px; z-index: 2147483647;
        display: flex; align-items: center; gap: 6px; padding: 9px;
        border: 1px solid #59647a; border-radius: 11px;
        background: #171b25; color: #f3f5fa;
        box-shadow: 0 8px 36px rgba(0,0,0,.4);
        font: 13px Segoe UI, sans-serif;
      }
      #__session_browser_find_bar[hidden] { display: none; }
      #__session_browser_find_bar input[type="search"] {
        box-sizing: border-box; width: min(320px, 42vw); min-width: 130px;
        padding: 8px 10px; border: 1px solid #515c72; border-radius: 7px;
        outline: none; background: #0e1118; color: #fff; font: inherit;
      }
      #__session_browser_find_bar button {
        border: 1px solid #515c72; border-radius: 7px; padding: 7px 10px;
        background: #293247; color: #fff; cursor: pointer; font: inherit;
      }
      #__session_browser_find_bar button:hover { background: #394866; }
      #__session_browser_find_bar label {
        display: flex; align-items: center; gap: 4px; white-space: nowrap;
        color: #d3d8e4; font: 12px Segoe UI, sans-serif;
      }
    </style>
    <input type="search" aria-label="Найти на странице" placeholder="Найти на странице…">
    <label><input type="checkbox"> Aa</label>
    <button type="button" data-direction="previous" title="Предыдущее совпадение">↑</button>
    <button type="button" data-direction="next" title="Следующее совпадение">↓</button>
    <button type="button" data-close title="Закрыть поиск">×</button>
  `;
  document.documentElement.appendChild(bar);

  const input = bar.querySelector('input[type="search"]');
  const matchCase = bar.querySelector('input[type="checkbox"]');
  let lastQuery = "";
  let lastCase = false;

  const send = (direction) => {
    const query = input.value.trim();
    if (!query) return;
    const next = query === lastQuery && matchCase.checked === lastCase;
    lastQuery = query;
    lastCase = matchCase.checked;
    window.location.href =
      "https://session-browser.invalid/find/" + encodeURIComponent(query) +
      "?direction=" + direction +
      "&match=" + (matchCase.checked ? "1" : "0") +
      "&next=" + (next ? "1" : "0");
  };

  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      send(event.shiftKey ? "previous" : "next");
    }
  });
  bar.querySelectorAll("button[data-direction]").forEach((button) => {
    button.addEventListener("click", () => send(button.dataset.direction));
  });
  const close = () => {
    bar.remove();
    window.location.href = "https://session-browser.invalid/find/close";
  };
  bar.querySelector("[data-close]").addEventListener("click", close);
  input.focus();
})();
"#;

const FIND_BAR_CLOSE_SCRIPT: &str = r#"
(() => document.getElementById("__session_browser_find_bar")?.remove())();
"#;

fn show_saved_password_chooser(
    browser: &mut Browser,
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    internal_pages: &Mutex<HashSet<String>>,
) {
    let Some(mut frame) = browser.main_frame() else { return; };
    let page_url = CefString::from(&frame.url()).to_string();
    let Ok(parsed) = url::Url::parse(&page_url) else { return; };
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        show_autofill_notice(&mut frame, "Автозаполнение доступно только на обычных HTTP(S)-сайтах.");
        return;
    }
    let origin = parsed.origin().ascii_serialization();

    let (anonymous, status, choices) = {
        let Ok(guard) = session_context.lock() else {
            show_autofill_notice(&mut frame, "Состояние браузера сейчас недоступно.");
            return;
        };
        let Some(context) = guard.as_ref() else {
            show_autofill_notice(&mut frame, "Состояние браузера сейчас недоступно.");
            return;
        };
        if context.is_anonymous_tab(tab_id) {
            (true, None, Vec::new())
        } else {
            let vault = context.password_vault();
            let status = vault.status();
            let choices = if status.unlocked {
                vault.entries().unwrap_or_default()
                    .into_iter()
                    .filter(|entry| entry.origin == origin)
                    .map(|entry| (entry.id, entry.title, entry.username))
                    .collect()
            } else {
                Vec::new()
            };
            (false, Some(status), choices)
        }
    };

    if anonymous {
        show_autofill_notice(&mut frame, "В анонимной вкладке сохранённые пароли недоступны.");
        return;
    }
    let Some(status) = status else {
        show_autofill_notice(&mut frame, "Хранилище паролей недоступно.");
        return;
    };
    if !status.unlocked {
        let page_url = resources::password_vault_page_url(Some(&status), &[], Some(
            "Разблокируйте хранилище, затем повторите Ctrl+Shift+F."
        ));
        load_internal_page(browser, internal_pages, page_url);
        return;
    }
    if choices.is_empty() {
        show_autofill_notice(&mut frame, "Для этого сайта нет сохранённых учётных данных.");
        return;
    }

    let encoded = serde_json::to_string(&choices).unwrap_or_else(|_| "[]".to_owned());
    let mut script = zeroize::Zeroizing::new(format!(r#"
(() => {{
  const old = document.getElementById("__session_browser_autofill_host");
  if (old) old.remove();
  const entries = {encoded};
  const host = document.createElement("div");
  host.id = "__session_browser_autofill_host";
  const shadow = host.attachShadow({{mode:"closed"}});
  const style = document.createElement("style");
  style.textContent = " :host {{ all:initial; position:fixed; z-index:2147483647; right:18px; top:18px; }} .card {{ box-sizing:border-box; width:min(390px,calc(100vw - 36px)); max-height:70vh; overflow:auto; padding:15px; border:1px solid #596782; border-radius:13px; background:#171d29; color:#f3f5fa; box-shadow:0 8px 36px #0009; font:14px Segoe UI,sans-serif; }} header {{ display:flex; align-items:center; justify-content:space-between; gap:12px; margin-bottom:10px; }} strong {{ font-size:15px; }} button {{ border:1px solid #515c72; border-radius:8px; padding:7px 10px; background:#293247; color:#fff; cursor:pointer; font:inherit; }} .choice {{ display:flex; flex-direction:column; gap:3px; width:100%; margin-top:7px; padding:10px 12px; text-align:left; color:#fff; text-decoration:none; }} .choice small {{ color:#c0c8d8; font-size:12px; }} .footer {{ color:#aab2c2; padding:8px 0; }}";
  const card = document.createElement("section");
  card.className = "card";
  const header = document.createElement("header");
  const heading = document.createElement("strong");
  heading.textContent = "Выберите учётную запись";
  const close = document.createElement("button");
  close.type = "button";
  close.textContent = "Закрыть";
  close.addEventListener("click", () => host.remove());
  header.append(heading, close);
  card.append(header);
  for (const [id, title, username] of entries) {{
    const link = document.createElement("a");
    link.className = "choice";
    link.href = "https://session-browser.invalid/vault/autofill/" + encodeURIComponent(id);
    const name = document.createElement("strong");
    name.textContent = title || "Сохранённая учётная запись";
    const login = document.createElement("small");
    login.textContent = username;
    link.append(name, login);
    card.append(link);
  }}
  const footer = document.createElement("p");
  footer.className = "footer";
  footer.textContent = "Данные будут подставлены в форму. Отправка формы не выполняется.";
  card.append(footer);
  shadow.append(style, card);
  (document.body || document.documentElement).append(host);
}})();
"#));
    let script_cef = CefString::from(script.as_str());
    let source = CefString::from("https://session-browser.invalid/password-autofill-chooser");
    frame.execute_java_script(Some(&script_cef), Some(&source), 0);
    use zeroize::Zeroize;
    script.zeroize();
}

fn show_autofill_notice(frame: &mut Frame, message: &str) {
    let encoded = serde_json::to_string(message).unwrap_or_else(|_| "\"Готово\"".to_owned());
    let mut script = zeroize::Zeroizing::new(format!(
        "(()=>{{const old=document.getElementById('__session_browser_autofill_notice');if(old)old.remove();const n=document.createElement('div');n.id='__session_browser_autofill_notice';n.textContent={encoded};n.style.cssText='position:fixed;z-index:2147483647;right:18px;top:18px;padding:12px 16px;border-radius:10px;background:#1c2332;color:#fff;font:14px Segoe UI,sans-serif;box-shadow:0 6px 28px #0008';document.documentElement.appendChild(n);setTimeout(()=>n.remove(),3500);}})();"
    ));
    let script_cef = CefString::from(script.as_str());
    let source = CefString::from("https://session-browser.invalid/password-autofill-notice");
    frame.execute_java_script(Some(&script_cef), Some(&source), 0);
    use zeroize::Zeroize;
    script.zeroize();
}

fn show_find_bar(browser: &mut Browser) {
    if let Some(frame) = browser.main_frame() {
        let script = CefString::from(FIND_BAR_SCRIPT);
        let source = CefString::from("https://session-browser.invalid/find-bar");
        frame.execute_java_script(Some(&script), Some(&source), 0);
    }
}

fn close_find_bar(browser: &mut Browser) {
    if let Some(frame) = browser.main_frame() {
        let script = CefString::from(FIND_BAR_CLOSE_SCRIPT);
        let source = CefString::from("https://session-browser.invalid/find-bar-close");
        frame.execute_java_script(Some(&script), Some(&source), 0);
    }
    if let Some(host) = browser.host() {
        host.stop_finding(1);
    }
}

const MAX_INTERNAL_PAGES: usize = 8;

fn register_internal_page(internal_pages: &Mutex<HashSet<String>>, url: &str) {
    if let Ok(mut pages) = internal_pages.lock() {
        if pages.len() >= MAX_INTERNAL_PAGES && !pages.contains(url) {
            pages.clear();
        }
        pages.insert(url.to_owned());
    }
}

fn load_internal_page(
    browser: &Browser,
    internal_pages: &Mutex<HashSet<String>>,
    url: String,
) {
    register_internal_page(internal_pages, &url);
    if let Some(frame) = browser.main_frame() {
        let url = CefString::from(url.as_str());
        frame.load_url(Some(&url));
    }
}

fn zoom_page(
    browser: &Browser,
    inner: &Arc<Mutex<SessionHandler>>,
    command: ZoomCommand,
) {
    let Some(host) = browser.host() else {
        return;
    };
    if host.can_zoom(command) == 0 {
        return;
    }
    host.zoom(command);
    let level = host.zoom_level();
    if let Ok(mut inner) = inner.lock() {
        if !inner.set_site_zoom_for_browser(browser, level) {
            inner.set_global_zoom_level(level);
        }
    }
}

fn open_downloads_directory() -> std::io::Result<()> {
    use std::{fs, process::Command};

    let directory = crate::shared::storage::application_data_dir()?.join("Downloads");
    fs::create_dir_all(&directory)?;

    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("explorer.exe");
        command.arg(&directory);
        command
    };

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(&directory);
        command
    };

    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(&directory);
        command
    };

    command.spawn().map(|_| ())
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
        start_page_url: String,
        internal_pages: Arc<Mutex<HashSet<String>>>,
        inner: Arc<Mutex<SessionHandler>>,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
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
                BrowserShortcut::ZoomIn => zoom_page(browser, &self.inner, ZoomCommand::IN),
                BrowserShortcut::ZoomOut => zoom_page(browser, &self.inner, ZoomCommand::OUT),
                BrowserShortcut::ZoomReset => zoom_page(browser, &self.inner, ZoomCommand::RESET),
                BrowserShortcut::Print => {
                    if let Some(host) = browser.host() {
                        host.print();
                    }
                }
                BrowserShortcut::ToggleFullscreen => {
                    let Some(view) = browser_view_get_for_browser(Some(browser)) else {
                        return 1;
                    };
                    if let Some(window) = view.window() {
                        window.set_fullscreen(if window.is_fullscreen() == 0 { 1 } else { 0 });
                    }
                }
                BrowserShortcut::OpenDeveloperTools => {
                    if let Some(host) = browser.host() {
                        if let Some(mut client) = host.client() {
                            let window_info = WindowInfo {
                                runtime_style: host.runtime_style(),
                                ..Default::default()
                            };
                            let settings = BrowserSettings::default();
                            host.show_dev_tools(
                                Some(&window_info),
                                Some(&mut client),
                                Some(&settings),
                                None,
                            );
                        }
                    }
                }
                BrowserShortcut::ViewSource => {
                    if let Some(frame) = browser.main_frame() {
                        frame.view_source();
                    }
                }
                BrowserShortcut::NewIsolatedGroup => {
                    let Some(frame) = browser.main_frame() else {
                        return 1;
                    };
                    let url = CefString::from(&frame.url()).to_string();
                    if let Some(host) = browser.host() {
                        open_isolated_group_window(
                            self.session_context.clone(),
                            self.inner.clone(),
                            host.runtime_style(),
                            &url,
                        );
                    }
                }
                BrowserShortcut::NewWindow | BrowserShortcut::NewPrivateWindow => {
                    let Some(host) = browser.host() else {
                        return 1;
                    };
                    let anonymous = shortcut == BrowserShortcut::NewPrivateWindow;
                    open_new_browser_window(
                        self.session_context.clone(),
                        self.inner.clone(),
                        &self.tab_id,
                        host.runtime_style(),
                        anonymous,
                    );
                }
                BrowserShortcut::NewTab => {
                    if !open_new_tab_in_window(&self.tab_state) {
                        if let Some(host) = browser.host() {
                            open_new_browser_window(
                                self.session_context.clone(),
                                self.inner.clone(),
                                &self.tab_id,
                                host.runtime_style(),
                                false,
                            );
                        }
                    }
                }
                BrowserShortcut::ReopenClosedTab => {
                    if !reopen_closed_tab_in_window(&self.tab_state) {
                        if let Some(host) = browser.host() {
                            reopen_closed_browser_tab(
                                self.session_context.clone(),
                                self.inner.clone(),
                                host.runtime_style(),
                            );
                        }
                    }
                }
                BrowserShortcut::StopLoading => {
                    close_find_bar(browser);
                    browser.stop_load();
                },
                BrowserShortcut::CloseWindow => {
                    if !close_active_tab_in_window(&self.tab_state) {
                        if let Some(host) = browser.host() {
                            host.close_browser(0);
                        }
                    }
                }
                BrowserShortcut::CloseAllWindows => {
                    if let Ok(mut inner) = self.inner.lock() {
                        inner.close_all_browsers(false);
                    }
                }
                BrowserShortcut::MoveTabLeft => {
                    move_active_tab_in_window(&self.tab_state, -1);
                }
                BrowserShortcut::MoveTabRight => {
                    move_active_tab_in_window(&self.tab_state, 1);
                }
                BrowserShortcut::NextBrowserWindow => {
                    if !activate_tab_in_window(&self.tab_state, Some(1), None) {
                        if let Ok(mut inner) = self.inner.lock() {
                            inner.focus_relative_browser(Some(browser), 1);
                        }
                    }
                }
                BrowserShortcut::PreviousBrowserWindow => {
                    if !activate_tab_in_window(&self.tab_state, Some(-1), None) {
                        if let Ok(mut inner) = self.inner.lock() {
                            inner.focus_relative_browser(Some(browser), -1);
                        }
                    }
                }
                BrowserShortcut::FocusBrowserWindow(number) => {
                    if !activate_tab_in_window(&self.tab_state, None, Some(number)) {
                        if let Ok(mut inner) = self.inner.lock() {
                            inner.focus_browser_number(number);
                        }
                    }
                }
                BrowserShortcut::Home => {
                    if let Some(frame) = browser.main_frame() {
                        let url = CefString::from(self.start_page_url.as_str());
                        frame.load_url(Some(&url));
                    }
                }
                BrowserShortcut::ShowDownloads => {
                    let downloads_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        resources::downloads_page_url(
                            session_context.library().downloads.as_slice(),
                            !session_context.is_anonymous_tab(&self.tab_id),
                        )
                    };
                    register_internal_page(&self.internal_pages, &downloads_url);
                    if let Some(frame) = browser.main_frame() {
                        let url = CefString::from(downloads_url.as_str());
                        frame.load_url(Some(&url));
                    }
                }
                BrowserShortcut::ShowHistory => {
                    let history_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        resources::history_page_url(
                            session_context.library().history.as_slice(),
                            !session_context.is_anonymous_tab(&self.tab_id),
                        )
                    };
                    load_internal_page(browser, &self.internal_pages, history_url);
                }
                BrowserShortcut::ShowBookmarks => {
                    let bookmarks_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        resources::bookmarks_page_url(
                            session_context.library().bookmarks.as_slice(),
                            !session_context.is_anonymous_tab(&self.tab_id),
                        )
                    };
                    load_internal_page(browser, &self.internal_pages, bookmarks_url);
                }
                BrowserShortcut::ShowSitePermissions => {
                    let Some(frame) = browser.main_frame() else {
                        return 1;
                    };
                    let page_url = CefString::from(&frame.url()).to_string();
                    let Ok(parsed) = url::Url::parse(&page_url) else {
                        return 1;
                    };
                    if !matches!(parsed.scheme(), "http" | "https") {
                        return 1;
                    }
                    let Some(origin) = session_browser_core::permissions::canonical_origin(
                        &parsed.origin().ascii_serialization(),
                    ) else {
                        return 1;
                    };
                    let site_permissions_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        let permissions = session_context.site_permissions(&self.tab_id, &origin);
                        let can_edit = !session_context.is_anonymous_tab(&self.tab_id);
                        let inherited_defaults = crate::shared::sessions::context::SITE_PERMISSION_NAMES
                            .iter()
                            .copied()
                            .map(|permission| (
                                permission,
                                if can_edit {
                                    session_context.permission_default(&self.tab_id, permission)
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
                    load_internal_page(browser, &self.internal_pages, site_permissions_url);
                }
                BrowserShortcut::ShowSettings => {
                    let settings_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        resources::settings_page_url(session_context.settings())
                    };
                    load_internal_page(browser, &self.internal_pages, settings_url);
                }
                BrowserShortcut::ShowAccounts => {
                    let accounts_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        resources::accounts_page_url(
                            session_context.accounts(),
                            !session_context.is_anonymous_tab(&self.tab_id),
                        )
                    };
                    load_internal_page(browser, &self.internal_pages, accounts_url);
                }
                BrowserShortcut::ShowGroups => {
                    let groups_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        resources::groups_page_url(
                            session_context.workspace().groups(),
                            !session_context.is_anonymous_tab(&self.tab_id),
                        )
                    };
                    load_internal_page(browser, &self.internal_pages, groups_url);
                }
                BrowserShortcut::FindInPage => show_find_bar(browser),
                BrowserShortcut::AutofillSavedPassword => {
                    show_saved_password_chooser(
                        browser,
                        &self.session_context,
                        &self.tab_id,
                        &self.internal_pages,
                    );
                }

                BrowserShortcut::ShowPasswordVault => {
                    let page_url = {
                        let Ok(session_context) = self.session_context.lock() else {
                            return 1;
                        };
                        let Some(session_context) = session_context.as_ref() else {
                            return 1;
                        };
                        if session_context.is_anonymous_tab(&self.tab_id) {
                            resources::password_vault_page_url(None, &[], None)
                        } else {
                            let vault = session_context.password_vault();
                            let status = vault.status();
                            let entries = if status.unlocked {
                                vault.entries().unwrap_or_default()
                            } else {
                                Vec::new()
                            };
                            resources::password_vault_page_url(Some(&status), &entries, None)
                        }
                    };
                    load_internal_page(browser, &self.internal_pages, page_url);
                }
                BrowserShortcut::OpenDownloadsDirectory => {
                    if let Err(error) = open_downloads_directory() {
                        eprintln!("Failed to open the downloads directory: {error}");
                    }
                }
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
        assert_eq!(
            classify_shortcut(&key_event(187, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ZoomIn)
        );
        assert_eq!(
            classify_shortcut(&key_event(189, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::ZoomOut)
        );
        assert_eq!(
            classify_shortcut(&key_event(48, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::ZoomReset)
        );
        assert_eq!(
            classify_shortcut(&key_event(70, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::AutofillSavedPassword)
        );
        assert_eq!(
            classify_shortcut(&key_event(70, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::FindInPage)
        );
        assert_eq!(
            classify_shortcut(&key_event(80, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ShowSitePermissions)
        );
        assert_eq!(
            classify_shortcut(&key_event(80, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::Print)
        );
        assert_eq!(
            classify_shortcut(&key_event(122, 0)),
            Some(BrowserShortcut::ToggleFullscreen)
        );
        assert_eq!(
            classify_shortcut(&key_event(123, 0)),
            Some(BrowserShortcut::OpenDeveloperTools)
        );
        assert_eq!(
            classify_shortcut(&key_event(73, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::OpenDeveloperTools)
        );
        assert_eq!(
            classify_shortcut(&key_event(85, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::ViewSource)
        );
        assert_eq!(
            classify_shortcut(&key_event(78, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::NewWindow)
        );
        assert_eq!(
            classify_shortcut(&key_event(84, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ReopenClosedTab)
        );
        assert_eq!(
            classify_shortcut(&key_event(84, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::NewTab)
        );
        assert_eq!(
            classify_shortcut(&key_event(78, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::NewPrivateWindow)
        );
        assert_eq!(
            classify_shortcut(&key_event(71, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::NewIsolatedGroup)
        );
        assert_eq!(
            classify_shortcut(&key_event(27, 0)),
            Some(BrowserShortcut::StopLoading)
        );
        assert_eq!(
            classify_shortcut(&key_event(27, MODIFIER_PRIMARY)),
            None
        );
        assert_eq!(
            classify_shortcut(&key_event(87, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::CloseWindow)
        );
        assert_eq!(
            classify_shortcut(&key_event(87, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::CloseAllWindows)
        );
        assert_eq!(
            classify_shortcut(&key_event(33, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::MoveTabLeft)
        );
        assert_eq!(
            classify_shortcut(&key_event(34, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::MoveTabRight)
        );
        assert_eq!(
            classify_shortcut(&key_event(9, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::NextBrowserWindow)
        );
        assert_eq!(
            classify_shortcut(&key_event(9, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::PreviousBrowserWindow)
        );
        assert_eq!(
            classify_shortcut(&key_event(49, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::FocusBrowserWindow(1))
        );
        assert_eq!(
            classify_shortcut(&key_event(57, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::FocusBrowserWindow(9))
        );
        assert_eq!(
            classify_shortcut(&key_event(105, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::FocusBrowserWindow(9))
        );
        assert_eq!(
            classify_shortcut(&key_event(36, MODIFIER_ALT)),
            Some(BrowserShortcut::Home)
        );
        assert_eq!(
            classify_shortcut(&key_event(74, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::ShowDownloads)
        );
        assert_eq!(
            classify_shortcut(&key_event(74, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::OpenDownloadsDirectory)
        );
        assert_eq!(
            classify_shortcut(&key_event(72, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::ShowHistory)
        );
        assert_eq!(
            classify_shortcut(&key_event(79, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ShowBookmarks)
        );
        assert_eq!(
            classify_shortcut(&key_event(188, MODIFIER_PRIMARY)),
            Some(BrowserShortcut::ShowSettings)
        );
        assert_eq!(
            classify_shortcut(&key_event(77, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ShowAccounts)
        );
        assert_eq!(
            classify_shortcut(&key_event(65, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ShowGroups)
        );
        assert_eq!(
            classify_shortcut(&key_event(76, MODIFIER_PRIMARY | MODIFIER_SHIFT)),
            Some(BrowserShortcut::ShowPasswordVault)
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
