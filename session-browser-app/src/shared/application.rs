use cef::*;
use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};

use super::{
    engine::cef::{SessionBrowserClient, SessionHandler},
    sessions::SessionContext,
    ui::{branding, resources},
};

wrap_window_delegate! {
    struct SessionWindowDelegate {
        browser_view: RefCell<Option<BrowserView>>,
        runtime_style: RuntimeStyle,
        initial_show_state: ShowState,
        close_tab_context: Option<Arc<Mutex<Option<SessionContext>>>>,
        close_tab_id: Option<String>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size {
                width: 800,
                height: 600,
            }
        }
    }

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            // Add the browser view and show the window.
            let browser_view = self.browser_view.borrow();
            let (Some(window), Some(browser_view)) = (window, browser_view.as_ref()) else {
                return;
            };
            let mut view = View::from(browser_view);
            window.add_child_view(Some(&mut view));

            let initial_title = CefString::from(branding::PRODUCT_TITLE);
            window.set_title(Some(&initial_title));

            if self.initial_show_state != ShowState::HIDDEN {
                window.show();
            }
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            let mut browser_view = self.browser_view.borrow_mut();
            *browser_view = None;
            drop(browser_view);

            if let (Some(session_context), Some(tab_id)) =
                (&self.close_tab_context, self.close_tab_id.as_deref())
            {
                if let Ok(mut context_guard) = session_context.lock() {
                    if let Some(context) = context_guard.as_mut() {
                        if let Err(error) = context.close_tab(tab_id) {
                            eprintln!("Failed to close browser tab {tab_id}: {error}");
                        }
                    }
                }
            }
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            // Allow the window to close if the browser says it's OK.
            let browser_view = self.browser_view.borrow();
            let browser_view = browser_view.as_ref().expect("BrowserView is None");
            if let Some(browser) = browser_view.browser() {
                let browser_host = browser.host().expect("BrowserHost is None");
                browser_host.try_close_browser()
            } else {
                1
            }
        }

        fn initial_show_state(&self, _window: Option<&mut Window>) -> ShowState {
            self.initial_show_state
        }

        fn window_runtime_style(&self) -> RuntimeStyle {
            self.runtime_style
        }
    }
}

wrap_browser_view_delegate! {
    struct SessionBrowserViewDelegate {
        runtime_style: RuntimeStyle,
    }

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        fn on_popup_browser_view_created(
            &self,
            _browser_view: Option<&mut BrowserView>,
            popup_browser_view: Option<&mut BrowserView>,
            _is_devtools: i32,
        ) -> i32 {
            // Create a new top-level Window for the popup. It will show itself after
            // creation.
            let mut window_delegate = SessionWindowDelegate::new(
                RefCell::new(popup_browser_view.cloned()),
                self.runtime_style,
                ShowState::NORMAL,
                None,
                None,
            );
            window_create_top_level(Some(&mut window_delegate));

            // We created the Window.
            1
        }

        fn browser_runtime_style(&self) -> RuntimeStyle {
            self.runtime_style
        }

        fn chrome_toolbar_type(
            &self,
            _browser_view: Option<&mut BrowserView>,
        ) -> ChromeToolbarType {
            // CEF supplies its native navigation toolbar only for Chrome style.
            // Alloy uses its own Views integration and must not request it.
            if self.runtime_style == RuntimeStyle::ALLOY {
                ChromeToolbarType::NONE
            } else {
                ChromeToolbarType::NORMAL
            }
        }
    }
}

wrap_app! {
    pub struct SessionApp;

    impl App {
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(SessionBrowserProcessHandler::new(Arc::new(Mutex::new(None))))
        }
    }
}

wrap_browser_process_handler! {
    struct SessionBrowserProcessHandler {
        session_context: Arc<Mutex<Option<SessionContext>>>,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            debug_assert_ne!(currently_on(ThreadId::UI), 0);

            // Check if Alloy style will be used.
            let command_line = command_line_get_global().expect("Failed to get command line");
            let use_alloy_style =
                command_line.has_switch(Some(&CefString::from("use-alloy-style"))) != 0;
            let runtime_style = if use_alloy_style {
                RuntimeStyle::ALLOY
            } else {
                RuntimeStyle::DEFAULT
            };

            // Restore the workspace and profile-backed CEF context. The first
            // saved regular tab is activated; anonymous tabs are never restored.
            let (
                mut request_context,
                active_tab_id,
                saved_url,
                open_start_page,
                library,
                anonymous_tab,
                search_provider,
            ) = {
                let mut session_context = self
                    .session_context
                    .lock()
                    .expect("Failed to lock {session::browser} [R] workspace");
                if session_context.is_none() {
                    *session_context = Some(
                        SessionContext::new()
                            .expect("Failed to initialize the {session::browser} [R] workspace"),
                    );
                }

                let session_context = session_context
                    .as_mut()
                    .expect("{session::browser} [R] workspace is unavailable");
                let active_tab_id = session_context
                    .active_tab_id()
                    .expect("The restored workspace has no active startup tab")
                    .to_owned();
                let saved_url = session_context.tab_url(&active_tab_id).map(str::to_owned);
                let open_start_page = session_context.settings().open_start_page_on_startup;
                let library = session_context.library().clone();
                let anonymous_tab = session_context.is_anonymous_tab(&active_tab_id);
                let search_provider = session_context.settings().search_provider;
                let request_context = session_context
                    .context_for_tab(&active_tab_id)
                    .expect("Failed to create the initial CEF request context")
                    .clone();
                (
                    request_context,
                    active_tab_id,
                    saved_url,
                    open_start_page,
                    library,
                    anonymous_tab,
                    search_provider,
                )
            };

            // One shared browser lifecycle handler serves all CEF clients and
            // flushes durable state after the final browser window closes.
            let _handler =
                SessionHandler::new(use_alloy_style, self.session_context.clone());
            let internal_start_page_url =
                resources::start_page_url_with_provider(&library, !anonymous_tab, search_provider);
            let mut client = self
                .client_for_tab(&active_tab_id, &internal_start_page_url)
                .expect("Failed to create the initial CEF client");

            // Specify CEF browser settings here.
            let settings = BrowserSettings::default();

            // Respect an explicit --url=... override; otherwise open the bundled
            // Session Browser start page without making a network request.
            let command_line_url =
                CefString::from(&command_line.switch_value(Some(&CefString::from("url"))))
                    .to_string();
            let url = if !command_line_url.is_empty() {
                command_line_url
            } else if let Some(saved_url) = saved_url {
                saved_url
            } else if open_start_page {
                internal_start_page_url.clone()
            } else {
                "about:blank".to_owned()
            };
            let url = CefString::from(url.as_str());

            // CEF Views is the default so the native BrowserView toolbar is
            // available. Pass `--use-native` to use the platform host window.
            let use_views = command_line.has_switch(Some(&CefString::from("use-native"))) == 0;

            // If using Views create the browser using the Views framework, otherwise
            // create the browser using the native platform framework.
            if use_views {
                // Create the BrowserView.
                let mut delegate = SessionBrowserViewDelegate::new(runtime_style);
                let browser_view = browser_view_create(
                    Some(&mut client),
                    Some(&url),
                    Some(&settings),
                    None,
                    Some(&mut request_context),
                    Some(&mut delegate),
                );

                // Optionally configure the initial show state.
                let initial_show_state = CefString::from(
                    &command_line.switch_value(Some(&CefString::from("initial-show-state"))),
                )
                .to_string();
                let initial_show_state = match initial_show_state.as_str() {
                    "minimized" => ShowState::MINIMIZED,
                    "maximized" => ShowState::MAXIMIZED,
                    // Hidden show state is only supported on MacOS.
                    #[cfg(target_os = "macos")]
                    "hidden" => ShowState::HIDDEN,
                    _ => ShowState::NORMAL,
                };

                // Create the Window. It will show itself after creation.
                let mut delegate = SessionWindowDelegate::new(
                    RefCell::new(browser_view),
                    runtime_style,
                    initial_show_state,
                    None,
                    None,
                );
                window_create_top_level(Some(&mut delegate));
            } else {
                // Information used when creating the native window.
                let window_info = WindowInfo {
                    runtime_style,
                    ..Default::default()
                };

                #[cfg(target_os = "windows")]
                let window_info = window_info.set_as_popup(Default::default(), "SessionBrowserRust");

                browser_host_create_browser(
                    Some(&window_info),
                    Some(&mut client),
                    Some(&url),
                    Some(&settings),
                    None,
                    Some(&mut request_context),
                );
            }
        }

    }
}

/// Open a new regular or anonymous browser window at the start page.
pub(super) fn open_new_browser_window(
    session_context: Arc<Mutex<Option<SessionContext>>>,
    handler: Arc<Mutex<SessionHandler>>,
    source_tab_id: &str,
    runtime_style: RuntimeStyle,
    anonymous: bool,
) {
    open_new_browser_window_at_url(
        session_context,
        handler,
        source_tab_id,
        runtime_style,
        anonymous,
        None,
    );
}

/// Open a sibling browser window at a validated page URL.
pub(super) fn open_new_browser_window_at_url(
    session_context: Arc<Mutex<Option<SessionContext>>>,
    handler: Arc<Mutex<SessionHandler>>,
    source_tab_id: &str,
    runtime_style: RuntimeStyle,
    anonymous: bool,
    initial_url: Option<String>,
) {
    let (tab_id, navigation_policy, mut request_context, start_page_url, url_to_load) = {
        let Ok(mut context_guard) = session_context.lock() else {
            eprintln!("Cannot create a browser window: session state is locked");
            return;
        };
        let Some(context) = context_guard.as_mut() else {
            eprintln!("Cannot create a browser window: session state is unavailable");
            return;
        };
        let source_policy = match context.navigation_policy(source_tab_id) {
            Ok(policy) => policy,
            Err(error) => {
                eprintln!("Cannot read source-tab navigation policy: {error}");
                return;
            }
        };
        let initial_url = if let Some(url) = initial_url {
            let parsed = match session_browser_core::core::security::parse_web_url(&url) {
                Ok(parsed) => parsed,
                Err(error) => {
                    eprintln!("Cannot parse new-window destination: {error:?}");
                    return;
                }
            };
            let target = session_browser_core::navigation::ParsedNavigationTarget {
                scheme: parsed.scheme(),
                hostname: parsed.host_str().unwrap_or_default(),
                has_username: !parsed.username().is_empty(),
                has_password: parsed.password().is_some(),
                is_about_blank: false,
            };
            if let Err(error) = session_browser_core::navigation::validate_navigation(
                &source_policy,
                &target,
            ) {
                eprintln!("New-window destination violates navigation policy: {error:?}");
                return;
            }
            Some(url)
        } else {
            None
        };
        let tab_id = match context.create_sibling_tab(source_tab_id, anonymous) {
            Ok(tab_id) => tab_id,
            Err(error) => {
                eprintln!("Cannot create a browser window: {error}");
                return;
            }
        };
        if let Some(url) = initial_url.as_deref() {
            if let Err(error) = context.update_tab_navigation(
                &tab_id,
                Some(url.to_owned()),
                "New tab",
            ) {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot open the requested page in a new window: {error}");
                return;
            }
        }
        let navigation_policy = match context.navigation_policy(&tab_id) {
            Ok(policy) => policy,
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot read browser-tab policy: {error}");
                return;
            }
        };
        let request_context = match context.context_for_tab(&tab_id) {
            Ok(request_context) => request_context.clone(),
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot create a browser profile: {error}");
                return;
            }
        };
        let start_page_url = resources::start_page_url_with_provider(context.library(), !anonymous, context.settings().search_provider);
        let url_to_load = initial_url.unwrap_or_else(|| start_page_url.clone());
        (tab_id, navigation_policy, request_context, start_page_url, url_to_load)
    };

    let url = CefString::from(url_to_load.as_str());
    let settings = BrowserSettings::default();
    let mut client = SessionBrowserClient::new(
        handler,
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
    );
    let mut browser_view_delegate = SessionBrowserViewDelegate::new(runtime_style);
    let Some(browser_view) = browser_view_create(
        Some(&mut client),
        Some(&url),
        Some(&settings),
        None,
        Some(&mut request_context),
        Some(&mut browser_view_delegate),
    ) else {
        if let Ok(mut context_guard) = session_context.lock() {
            if let Some(context) = context_guard.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        eprintln!("CEF failed to create the requested browser window");
        return;
    };

    let mut window_delegate = SessionWindowDelegate::new(
        RefCell::new(Some(browser_view)),
        runtime_style,
        ShowState::NORMAL,
        Some(session_context.clone()),
        Some(tab_id.clone()),
    );
    if window_create_top_level(Some(&mut window_delegate)).is_none() {
        if let Ok(mut context_guard) = session_context.lock() {
            if let Some(context) = context_guard.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        eprintln!("CEF failed to create the requested browser window");
    }
}

/// Open the current page in a new isolated session group.
pub(super) fn open_isolated_group_window(
    session_context: Arc<Mutex<Option<SessionContext>>>,
    handler: Arc<Mutex<SessionHandler>>,
    runtime_style: RuntimeStyle,
    initial_url: &str,
) {
    let (group_id, tab_id, navigation_policy, mut request_context, start_page_url) = {
        let Ok(mut context_guard) = session_context.lock() else {
            eprintln!("Cannot create an isolated session: workspace state is locked");
            return;
        };
        let Some(context) = context_guard.as_mut() else {
            eprintln!("Cannot create an isolated session: workspace state is unavailable");
            return;
        };
        let (group_id, tab_id) = match context.create_isolated_group_tab(initial_url, "Isolated session") {
            Ok(created) => created,
            Err(error) => {
                eprintln!("Cannot create an isolated session: {error}");
                return;
            }
        };
        let navigation_policy = match context.navigation_policy(&tab_id) {
            Ok(policy) => policy,
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot read isolated-session navigation policy: {error}");
                return;
            }
        };
        let request_context = match context.context_for_tab(&tab_id) {
            Ok(request_context) => request_context.clone(),
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot create isolated Chromium profile: {error}");
                return;
            }
        };
        let start_page_url = resources::start_page_url_with_provider(context.library(), true, context.settings().search_provider);
        (group_id, tab_id, navigation_policy, request_context, start_page_url)
    };

    let url = CefString::from(initial_url);
    let settings = BrowserSettings::default();
    let mut client = SessionBrowserClient::new(
        handler,
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
    );
    let mut browser_view_delegate = SessionBrowserViewDelegate::new(runtime_style);
    let Some(browser_view) = browser_view_create(
        Some(&mut client),
        Some(&url),
        Some(&settings),
        None,
        Some(&mut request_context),
        Some(&mut browser_view_delegate),
    ) else {
        if let Ok(mut context_guard) = session_context.lock() {
            if let Some(context) = context_guard.as_mut() {
                let _ = context.close_tab(&tab_id);
                let _ = context.close_group(&group_id);
            }
        }
        eprintln!("CEF failed to create the isolated-session browser view");
        return;
    };

    let mut window_delegate = SessionWindowDelegate::new(
        RefCell::new(Some(browser_view)),
        runtime_style,
        ShowState::NORMAL,
        Some(session_context.clone()),
        Some(tab_id.clone()),
    );
    if window_create_top_level(Some(&mut window_delegate)).is_none() {
        if let Ok(mut context_guard) = session_context.lock() {
            if let Some(context) = context_guard.as_mut() {
                let _ = context.close_tab(&tab_id);
                let _ = context.close_group(&group_id);
            }
        }
        eprintln!("CEF failed to create the isolated-session window");
    }
}

/// Open a new tab in a workspace group in its own CEF window.
/// A separate window is used until the native in-window BrowserView strip is wired.
pub(super) fn open_group_in_new_window(
    session_context: Arc<Mutex<Option<SessionContext>>>,
    handler: Arc<Mutex<SessionHandler>>,
    group_id: &str,
    runtime_style: RuntimeStyle,
) {
    let (tab_id, navigation_policy, mut request_context, start_page_url) = {
        let Ok(mut guard) = session_context.lock() else {
            eprintln!("Cannot open group: workspace state is locked");
            return;
        };
        let Some(context) = guard.as_mut() else {
            eprintln!("Cannot open group: workspace is unavailable");
            return;
        };
        let tab_id = match context.create_tab_in_group(group_id, false) {
            Ok(id) => id,
            Err(error) => {
                eprintln!("Cannot open group: {error}");
                return;
            }
        };
        let navigation_policy = match context.navigation_policy(&tab_id) {
            Ok(policy) => policy,
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot read group navigation policy: {error}");
                return;
            }
        };
        let request_context = match context.context_for_tab(&tab_id) {
            Ok(request_context) => request_context.clone(),
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot prepare the Chromium profile: {error}");
                return;
            }
        };
        let start_page_url = resources::start_page_url_with_provider(context.library(), true, context.settings().search_provider);
        (tab_id, navigation_policy, request_context, start_page_url)
    };

    let url = CefString::from(start_page_url.as_str());
    let settings = BrowserSettings::default();
    let mut client = SessionBrowserClient::new(
        handler,
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
    );
    let mut view_delegate = SessionBrowserViewDelegate::new(runtime_style);
    let Some(browser_view) = browser_view_create(
        Some(&mut client),
        Some(&url),
        Some(&settings),
        None,
        Some(&mut request_context),
        Some(&mut view_delegate),
    ) else {
        if let Ok(mut guard) = session_context.lock() {
            if let Some(context) = guard.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        eprintln!("CEF failed to create a BrowserView for the group");
        return;
    };

    let mut window_delegate = SessionWindowDelegate::new(
        RefCell::new(Some(browser_view)),
        runtime_style,
        ShowState::NORMAL,
        Some(session_context.clone()),
        Some(tab_id.clone()),
    );
    if window_create_top_level(Some(&mut window_delegate)).is_none() {
        if let Ok(mut guard) = session_context.lock() {
            if let Some(context) = guard.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        eprintln!("CEF failed to create a browser window for the group");
    }
}

/// Reopen the last regular tab closed in this browser process.
pub(super) fn reopen_closed_browser_tab(
    session_context: Arc<Mutex<Option<SessionContext>>>,
    handler: Arc<Mutex<SessionHandler>>,
    runtime_style: RuntimeStyle,
) {
    let (tab_id, navigation_policy, mut request_context, start_page_url, url_to_load) = {
        let Ok(mut context_guard) = session_context.lock() else {
            eprintln!("Cannot reopen a tab: session state is locked");
            return;
        };
        let Some(context) = context_guard.as_mut() else {
            eprintln!("Cannot reopen a tab: session state is unavailable");
            return;
        };
        let tab_id = match context.reopen_last_closed_tab() {
            Ok(Some(tab_id)) => tab_id,
            Ok(None) => return,
            Err(error) => {
                eprintln!("Cannot restore the last closed tab: {error}");
                return;
            }
        };
        let navigation_policy = match context.navigation_policy(&tab_id) {
            Ok(policy) => policy,
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot restore tab navigation policy: {error:?}");
                return;
            }
        };
        let request_context = match context.context_for_tab(&tab_id) {
            Ok(request_context) => request_context.clone(),
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot restore tab profile: {error}");
                return;
            }
        };
        let start_page_url = resources::start_page_url_with_provider(context.library(), true, context.settings().search_provider);
        let url_to_load = context
            .tab_url(&tab_id)
            .map(str::to_owned)
            .unwrap_or_else(|| start_page_url.clone());
        (tab_id, navigation_policy, request_context, start_page_url, url_to_load)
    };

    let url = CefString::from(url_to_load.as_str());
    let settings = BrowserSettings::default();
    let mut client = SessionBrowserClient::new(
        handler,
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
    );
    let mut browser_view_delegate = SessionBrowserViewDelegate::new(runtime_style);
    let Some(browser_view) = browser_view_create(
        Some(&mut client),
        Some(&url),
        Some(&settings),
        None,
        Some(&mut request_context),
        Some(&mut browser_view_delegate),
    ) else {
        if let Ok(mut context_guard) = session_context.lock() {
            if let Some(context) = context_guard.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        eprintln!("CEF failed to recreate the closed tab");
        return;
    };

    let mut window_delegate = SessionWindowDelegate::new(
        RefCell::new(Some(browser_view)),
        runtime_style,
        ShowState::NORMAL,
        Some(session_context.clone()),
        Some(tab_id.clone()),
    );
    if window_create_top_level(Some(&mut window_delegate)).is_none() {
        if let Ok(mut context_guard) = session_context.lock() {
            if let Some(context) = context_guard.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        eprintln!("CEF failed to create the restored tab window");
    }
}

impl SessionBrowserProcessHandler {
    fn client_for_tab(&self, tab_id: &str, start_page_url: &str) -> Option<Client> {
        let session_context = self.session_context.lock().ok()?;
        let navigation_policy = session_context.as_ref()?.navigation_policy(tab_id).ok()?;
        let handler = SessionHandler::instance()?;
        Some(SessionBrowserClient::new(
            handler,
            navigation_policy,
            tab_id.to_owned(),
            start_page_url.to_owned(),
            self.session_context.clone(),
            Arc::new(Mutex::new(std::collections::HashSet::new())),
        ))
    }
}
