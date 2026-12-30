use super::{
    platform::{platform_show_window, platform_title_change},
    tasks::{CloseBrowserWindowsTask, ShowBrowserWindowTask},
};
use crate::shared::{sessions::SessionContext, ui::branding};
use session_browser_core::data::DownloadRecord;

fn zoom_ratio_to_level(ratio: f32) -> f64 {
    f64::from(ratio.clamp(0.5, 3.0)).log(1.2)
}

fn zoom_level_to_ratio(level: f64) -> f32 {
    1.2_f64.powf(level).clamp(0.5, 3.0) as f32
}
use cef::*;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{SystemTime, UNIX_EPOCH},
};

fn get_data_uri(data: &[u8], mime_type: &str) -> String {
    let data = CefString::from(&base64_encode(Some(data)));
    let uri = CefString::from(&uriencode(Some(&data), 0)).to_string();
    format!("data:{mime_type};base64,{uri}")
}

static SESSION_HANDLER_INSTANCE: OnceLock<Weak<Mutex<SessionHandler>>> = OnceLock::new();

pub struct SessionHandler {
    is_alloy_style: bool,
    browser_list: Vec<Browser>,
    is_closing: bool,
    weak_self: Weak<Mutex<Self>>,
    session_context: Arc<Mutex<Option<SessionContext>>>,
    download_callbacks: HashMap<String, DownloadItemCallback>,
}

impl SessionHandler {
    pub fn instance() -> Option<Arc<Mutex<Self>>> {
        SESSION_HANDLER_INSTANCE
            .get()
            .and_then(|weak| weak.upgrade())
    }

    pub fn new(
        is_alloy_style: bool,
        session_context: Arc<Mutex<Option<SessionContext>>>,
    ) -> Arc<Mutex<Self>> {
        Arc::new_cyclic(|weak| {
            if let Err(instance) = SESSION_HANDLER_INSTANCE.set(weak.clone()) {
                assert_eq!(instance.strong_count(), 0, "Replacing a viable instance");
            }

            Mutex::new(Self {
                is_alloy_style,
                browser_list: Vec::new(),
                is_closing: false,
                weak_self: weak.clone(),
                session_context,
                download_callbacks: HashMap::new(),
            })
        })
    }

    pub(super) fn remember_download_callback(
        &mut self,
        record_id: String,
        callback: DownloadItemCallback,
    ) {
        self.download_callbacks.insert(record_id, callback);
    }

    pub(super) fn download_callback(&self, record_id: &str) -> Option<DownloadItemCallback> {
        self.download_callbacks.get(record_id).cloned()
    }

    pub(super) fn remove_download_callback(&mut self, record_id: &str) {
        self.download_callbacks.remove(record_id);
    }

    pub(super) fn can_download(&self, tab_id: &str, raw_url: &str) -> bool {
        let Ok(url) = session_browser_core::core::security::parse_web_url(raw_url) else {
            return false;
        };
        let Ok(context) = self.session_context.lock() else {
            return false;
        };
        let Some(context) = context.as_ref() else {
            return false;
        };
        let Ok(policy) = context.navigation_policy(tab_id) else {
            return false;
        };
        let target = session_browser_core::navigation::ParsedNavigationTarget {
            scheme: url.scheme(),
            hostname: url.host_str().unwrap_or_default(),
            has_username: !url.username().is_empty(),
            has_password: url.password().is_some(),
            is_about_blank: false,
        };
        session_browser_core::navigation::validate_navigation(&policy, &target).is_ok()
    }

    pub(super) fn record_download(&mut self, tab_id: &str, record: DownloadRecord) {
        let Ok(mut session_context) = self.session_context.lock() else {
            return;
        };
        let Some(session_context) = session_context.as_mut() else {
            return;
        };
        if session_context.is_anonymous_tab(tab_id) {
            return;
        }
        if let Err(error) = session_context.record_download(record) {
            eprintln!("Failed to persist {{session::browser}} [R] download metadata: {error}");
        }
    }

    /// Record main-frame address changes, including same-document SPA navigation.
    pub(super) fn on_address_change(
        &mut self,
        browser: Option<&mut Browser>,
        frame: Option<&mut Frame>,
        url: Option<&CefString>,
        tab_id: &str,
    ) {
        debug_assert_ne!(currently_on(ThreadId::UI), 0);

        let Some(frame) = frame else {
            return;
        };
        if frame.is_main() == 0 {
            return;
        }

        let Some(url) = url.map(CefString::to_string) else {
            return;
        };
        let Ok(url) = session_browser_core::core::security::parse_web_url(&url) else {
            // Internal data:, about:, and engine error pages never enter history.
            return;
        };

        let effective_zoom = if let Ok(mut session_context) = self.session_context.lock() {
            if let Some(session_context) = session_context.as_mut() {
                let title = session_context
                    .tab_title(tab_id)
                    .unwrap_or(url.as_str())
                    .to_owned();
                let visited_at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    .min(i64::MAX as u64) as i64;
                if let Err(error) = session_context.record_tab_navigation(
                    tab_id,
                    url.to_string(),
                    title,
                    visited_at,
                ) {
                    eprintln!("Failed to persist {{session::browser}} [R] address change: {error}");
                }
                Some(session_context.zoom_for_url(url.as_str()))
            } else {
                None
            }
        } else {
            None
        };
        if let (Some(browser), Some(ratio)) = (browser, effective_zoom) {
            if let Some(host) = browser.host() {
                host.set_zoom_level(zoom_ratio_to_level(ratio));
            }
        }
    }

    pub(super) fn on_title_change(
        &mut self,
        browser: Option<&mut Browser>,
        title: Option<&CefString>,
        tab_id: &str,
    ) {
        debug_assert_ne!(currently_on(ThreadId::UI), 0);

        let title = title.map(CefString::to_string).unwrap_or_default();
        let mut browser = browser.cloned();

        // Address changes are tracked independently so SPA transitions do not
        // depend on title notifications. A title update only edits the row.
        let current_url = browser
            .as_ref()
            .and_then(|browser| browser.main_frame())
            .map(|frame| CefString::from(&frame.url()).to_string());
        if let Ok(mut session_context) = self.session_context.lock() {
            if let Some(session_context) = session_context.as_mut() {
                let update = current_url
                    .as_deref()
                    .and_then(|url| session_browser_core::core::security::parse_web_url(url).ok())
                    .map(|url| {
                        let visited_at = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs()
                            .min(i64::MAX as u64) as i64;
                        session_context.update_tab_title_and_history(
                            tab_id,
                            url.as_str(),
                            title.clone(),
                            visited_at,
                        )
                    })
                    .unwrap_or_else(|| session_context.update_tab_title(tab_id, title.clone()));
                if let Err(error) = update {
                    eprintln!("Failed to persist {{session::browser}} [R] tab title: {error}");
                }
            }
        }

        let branded_title = branding::window_title(&title);
        let branded_title = CefString::from(branded_title.as_str());

        if let Some(browser_view) = browser_view_get_for_browser(browser.as_mut()) {
            if let Some(window) = browser_view.window() {
                window.set_title(Some(&branded_title));
            }
        } else {
            // Apply the same suffix in native-window and Alloy modes on every
            // supported desktop platform.
            platform_title_change(browser.as_mut(), Some(&branded_title));
        }
    }

    pub(super) fn on_after_created(&mut self, browser: Option<&mut Browser>) {
        debug_assert_ne!(currently_on(ThreadId::UI), 0);

        let mut browser = browser.cloned().expect("Browser is None");

        // Apply the product identity before the first page title notification.
        let initial_title = CefString::from(branding::PRODUCT_TITLE);
        platform_title_change(Some(&mut browser), Some(&initial_title));

        // Sanity-check the configured runtime style.
        assert_eq!(
            browser.host().expect("BrowserHost is None").runtime_style(),
            if self.is_alloy_style {
                RuntimeStyle::ALLOY
            } else {
                RuntimeStyle::CHROME
            }
        );

        // Apply the effective per-origin zoom, falling back to the browser default.
        let initial_url = browser
            .main_frame()
            .map(|frame| CefString::from(&frame.url()).to_string());
        let zoom_ratio = self
            .session_context
            .lock()
            .ok()
            .and_then(|context| {
                context.as_ref().map(|context| {
                    initial_url
                        .as_deref()
                        .map_or(context.settings().zoom, |url| context.zoom_for_url(url))
                })
            })
            .unwrap_or(1.0);
        if let Some(host) = browser.host() {
            host.set_zoom_level(zoom_ratio_to_level(zoom_ratio));
        }

        // Add to the list of existing browsers.
        self.browser_list.push(browser);
    }

    pub(super) fn do_close(&mut self, _browser: Option<&mut Browser>) -> bool {
        debug_assert_ne!(currently_on(ThreadId::UI), 0);

        // Closing the main window requires special handling. See the DoClose()
        // documentation in the CEF header for a detailed destription of this
        // process.
        if self.browser_list.len() == 1 {
            // Set a flag to indicate that the window close should be allowed.
            self.is_closing = true;
        }

        // Allow the close. For windowed browsers this will result in the OS close
        // event being sent.
        false
    }

    pub(super) fn on_before_close(&mut self, browser: Option<&mut Browser>) {
        debug_assert_ne!(currently_on(ThreadId::UI), 0);

        // Remove from the list of existing browsers.
        let mut browser = browser.cloned().expect("Browser is None");
        if let Some(index) = self
            .browser_list
            .iter()
            .position(move |elem| elem.is_same(Some(&mut browser)) != 0)
        {
            self.browser_list.remove(index);
        }

        if self.browser_list.is_empty() {
            // Flush validated workspace/settings data before leaving the CEF loop.
            if let Ok(mut session_context) = self.session_context.lock() {
                if let Some(session_context) = session_context.as_mut() {
                    if let Err(error) = session_context.save() {
                        eprintln!("Failed to save {{session::browser}} [R] state: {error}");
                    }
                }
            }

            // All browser windows have closed. Quit the application message loop.
            quit_message_loop();
        }
    }

    pub(super) fn on_load_error(
        &mut self,
        _browser: Option<&mut Browser>,
        frame: Option<&mut Frame>,
        error_code: Errorcode,
        error_text: Option<&CefString>,
        failed_url: Option<&CefString>,
    ) {
        debug_assert_ne!(currently_on(ThreadId::UI), 0);

        // Allow Chrome to show the error page.
        if !self.is_alloy_style {
            return;
        }

        // Don't display an error for downloaded files.
        let error_code = sys::cef_errorcode_t::from(error_code);
        if error_code == sys::cef_errorcode_t::ERR_ABORTED {
            return;
        }
        let error_code = error_code as i32;

        let frame = frame.expect("Frame is None");

        // Display a load error message using a data: URI.
        let error_text = error_text.map(CefString::to_string).unwrap_or_default();
        let failed_url = failed_url.map(CefString::to_string).unwrap_or_default();
        let data = format!(
            r#"
            <html>
                <body bgcolor="white">
                    <h2>Failed to load URL {failed_url} with error {error_text} ({error_code}).</h2>
                </body>
            </html>
            "#
        );

        let uri = get_data_uri(data.as_bytes(), "text/html");
        let uri = CefString::from(uri.as_str());
        frame.load_url(Some(&uri));
    }

    pub fn show_main_window(&mut self) {
        let thread_id = ThreadId::UI;
        if currently_on(thread_id) == 0 {
            // Execute on the UI thread.
            let this = self
                .weak_self
                .upgrade()
                .expect("Weak reference to SessionHandler is None");
            let mut task = ShowBrowserWindowTask::new(this);
            post_task(thread_id, Some(&mut task));
            return;
        }

        let Some(mut main_browser) = self.browser_list.first().cloned() else {
            return;
        };

        if let Some(browser_view) = browser_view_get_for_browser(Some(&mut main_browser)) {
            // Show the window using the Views framework.
            if let Some(window) = browser_view.window() {
                window.show();
            }
        } else if self.is_alloy_style {
            platform_show_window(Some(&mut main_browser));
        }
    }

    pub fn close_all_browsers(&mut self, force_close: bool) {
        let thread_id = ThreadId::UI;
        if currently_on(thread_id) == 0 {
            // Execute on the UI thread.
            let this = self
                .weak_self
                .upgrade()
                .expect("Weak reference to SessionHandler is None");
            let mut task = CloseBrowserWindowsTask::new(this, force_close);
            post_task(thread_id, Some(&mut task));
            return;
        }

        for browser in self.browser_list.iter() {
            let browser_host = browser.host().expect("BrowserHost is None");
            browser_host.close_browser(force_close.into());
        }
    }

    /// Focus another open browser window relative to the window owning the key event.
    pub(super) fn focus_relative_browser(
        &mut self,
        current: Option<&mut Browser>,
        direction: i32,
    ) {
        let Some(mut current) = current.cloned() else {
            return;
        };
        let Some(current_index) = self
            .browser_list
            .iter()
            .position(|candidate| candidate.is_same(Some(&mut current)) != 0)
        else {
            return;
        };
        let len = self.browser_list.len();
        if len < 2 {
            return;
        }
        let target_index = (current_index as isize + direction as isize)
            .rem_euclid(len as isize) as usize;
        self.focus_browser_at(target_index);
    }

    /// Activate the Nth open browser window (1-based), wrapping index 9 to last.
    pub(super) fn focus_browser_number(&mut self, number: u8) {
        let index = if number == 9 {
            self.browser_list.len().saturating_sub(1)
        } else {
            number.saturating_sub(1) as usize
        };
        self.focus_browser_at(index);
    }

    fn focus_browser_at(&mut self, index: usize) {
        let Some(mut browser) = self.browser_list.get(index).cloned() else {
            return;
        };
        if let Some(view) = browser_view_get_for_browser(Some(&mut browser)) {
            if let Some(window) = view.window() {
                window.show();
                window.activate();
            }
        }
        if let Some(host) = browser.host() {
            host.set_focus(1);
        }
    }

    /// Persist and apply a zoom override to the active site's origin.
    /// Other open tabs on the same origin receive the same effective zoom.
    pub(super) fn set_site_zoom_for_browser(&mut self, browser: &Browser, level: f64) -> bool {
        let Some(frame) = browser.main_frame() else {
            return false;
        };
        let raw_url = CefString::from(&frame.url()).to_string();
        let Ok(url) = session_browser_core::core::security::parse_web_url(&raw_url) else {
            return false;
        };
        let origin = url.origin().ascii_serialization();
        let ratio = zoom_level_to_ratio(level);
        let saved = self
            .session_context
            .lock()
            .ok()
            .and_then(|mut context| {
                context
                    .as_mut()
                    .map(|context| context.set_site_zoom(&origin, ratio).is_ok())
            })
            .unwrap_or(false);
        if !saved {
            return false;
        }

        let target_level = zoom_ratio_to_level(ratio);
        if let Some(host) = browser.host() {
            host.set_zoom_level(target_level);
        }
        for candidate in &self.browser_list {
            let same_origin = candidate
                .main_frame()
                .map(|frame| CefString::from(&frame.url()).to_string())
                .and_then(|candidate_url| {
                    session_browser_core::core::security::parse_web_url(&candidate_url).ok()
                })
                .is_some_and(|candidate_url| {
                    candidate_url.origin().ascii_serialization() == origin
                });
            if same_origin {
                if let Some(host) = candidate.host() {
                    host.set_zoom_level(target_level);
                }
            }
        }
        true
    }

    /// Persist one CEF zoom level and apply it to every open browser window.
    pub(super) fn set_global_zoom_level(&mut self, level: f64) {
        self.set_global_zoom_ratio(zoom_level_to_ratio(level));
    }

    /// Apply a browser-wide zoom factor to all currently open CEF browsers.
    pub(super) fn set_global_zoom_ratio(&mut self, ratio: f32) {
        let ratio = ratio.clamp(0.5, 3.0);
        let level = zoom_ratio_to_level(ratio);
        for browser in &self.browser_list {
            if let Some(host) = browser.host() {
                host.set_zoom_level(level);
            }
        }

        if let Ok(mut context) = self.session_context.lock() {
            if let Some(context) = context.as_mut() {
                context.settings_mut().zoom = ratio;
                if let Err(error) = context.save() {
                    eprintln!("Failed to persist browser zoom setting: {error}");
                }
            }
        }
    }

    pub fn is_closing(&self) -> bool {
        self.is_closing
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    #[test]
    fn zoom_level_conversion_round_trips_supported_values() {
        for ratio in [0.5_f32, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 3.0] {
            let level = zoom_ratio_to_level(ratio);
            assert!((zoom_level_to_ratio(level) - ratio).abs() < 0.0001);
        }
    }

    #[test]
    fn zoom_level_conversion_clamps_out_of_range_values() {
        assert_eq!(zoom_level_to_ratio(-100.0), 0.5);
        assert_eq!(zoom_level_to_ratio(100.0), 3.0);
        assert_eq!(zoom_ratio_to_level(0.1), zoom_ratio_to_level(0.5));
        assert_eq!(zoom_ratio_to_level(5.0), zoom_ratio_to_level(3.0));
    }
}
