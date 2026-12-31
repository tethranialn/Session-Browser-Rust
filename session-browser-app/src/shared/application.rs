use cef::*;
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, Weak},
};

use super::{
    engine::cef::{SessionBrowserClient, SessionHandler},
    sessions::SessionContext,
    ui::{branding, resources},
};


#[derive(Clone)]
enum TabButtonAction {
    NewTab,
    Activate(String),
    TogglePinned(String),
    Duplicate(String),
    Close(String),
}

wrap_button_delegate! {
    struct SessionTabButtonDelegate {
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
        action: TabButtonAction,
    }

    impl ViewDelegate {}

    impl ButtonDelegate {
        fn on_button_pressed(&self, _button: Option<&mut Button>) {
            match &self.action {
                TabButtonAction::NewTab => {
                    open_new_tab_in_window(&self.tab_state);
                }
                TabButtonAction::Activate(tab_id) => {
                    if let Some(cell) = self.tab_state.upgrade() {
                        if let Ok(mut slot) = cell.lock() {
                            if let Some(state) = slot.as_mut() {
                                state.activate_tab(tab_id);
                            }
                        }
                    }
                }
                TabButtonAction::Duplicate(tab_id) => {
                    let duplicate_url = self.tab_state.upgrade().and_then(|cell| {
                        let slot = cell.lock().ok()?;
                        let state = slot.as_ref()?;
                        let raw_url = state
                            .tabs
                            .iter()
                            .find(|tab| tab.tab_id == *tab_id)
                            .and_then(|tab| tab.browser_view.browser())
                            .and_then(|browser| browser.main_frame())
                            .map(|frame| CefString::from(&frame.url()).to_string())?;
                        session_browser_core::core::security::parse_web_url(&raw_url)
                            .ok()
                            .map(|_| raw_url)
                    });
                    open_tab_in_window(&self.tab_state, tab_id, duplicate_url);
                }
                TabButtonAction::TogglePinned(tab_id) => {
                    if let Some(cell) = self.tab_state.upgrade() {
                        if let Ok(mut slot) = cell.lock() {
                            if let Some(state) = slot.as_mut() {
                                state.toggle_tab_pinned(tab_id);
                            }
                        }
                    }
                }
                TabButtonAction::Close(tab_id) => {
                    let browser = self.tab_state.upgrade().and_then(|cell| {
                        let slot = cell.lock().ok()?;
                        let state = slot.as_ref()?;
                        state
                            .tabs
                            .iter()
                            .find(|tab| tab.tab_id == *tab_id)
                            .and_then(|tab| tab.browser_view.browser())
                    });
                    if let Some(browser) = browser {
                        if let Some(host) = browser.host() {
                            host.try_close_browser();
                        }
                    }
                }
            }
        }
    }
}

struct WindowTabEntry {
    tab_id: String,
    title: String,
    browser_view: BrowserView,
    title_button: LabelButton,
    duplicate_button: LabelButton,
    pin_button: LabelButton,
    close_button: LabelButton,
}

pub(super) struct WindowTabState {
    window: Window,
    strip: Panel,
    content: Panel,
    strip_layout: BoxLayout,
    plus_button: LabelButton,
    tabs: Vec<WindowTabEntry>,
    active_tab_id: String,
    session_context: Arc<Mutex<Option<SessionContext>>>,
    handler: Arc<Mutex<SessionHandler>>,
    runtime_style: RuntimeStyle,
    tab_state: Weak<Mutex<Option<WindowTabState>>>,
    closing_window: bool,
}

impl WindowTabState {
    fn create(
        window: &Window,
        initial_view: BrowserView,
        initial_tab_id: String,
        session_context: Arc<Mutex<Option<SessionContext>>>,
        handler: Arc<Mutex<SessionHandler>>,
        runtime_style: RuntimeStyle,
        restore_group_tabs: bool,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
    ) -> Option<Self> {
        let root_settings = BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 0,
            default_flex: 1,
            ..Default::default()
        };
        let root_layout = window.set_to_box_layout(Some(&root_settings))?;

        let strip = panel_create(None)?;
        let strip_settings = BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 3,
            default_flex: 0,
            ..Default::default()
        };
        let strip_layout = strip.set_to_box_layout(Some(&strip_settings))?;
        let content = panel_create(None)?;
        content.set_to_fill_layout()?;

        let mut strip_view = View::from(&strip);
        let mut content_view = View::from(&content);
        window.add_child_view(Some(&mut strip_view));
        window.add_child_view(Some(&mut content_view));
        root_layout.set_flex_for_view(Some(&mut content_view), 1);

        let mut plus_delegate = SessionTabButtonDelegate::new(
            tab_state.clone(),
            TabButtonAction::NewTab,
        );
        let plus_label = CefString::from("＋");
        let plus_button = label_button_create(Some(&mut plus_delegate), Some(&plus_label))?;

        let mut state = Self {
            window: window.clone(),
            strip,
            content,
            strip_layout,
            plus_button,
            tabs: Vec::new(),
            active_tab_id: initial_tab_id.clone(),
            session_context: session_context.clone(),
            handler: handler.clone(),
            runtime_style,
            tab_state,
            closing_window: false,
        };
        if !state.add_browser_view(initial_tab_id.clone(), initial_view, "Новая вкладка") {
            return None;
        }

        // Restore the remaining tabs from the same workspace group in their
        // persisted order. Each BrowserView receives its own profile context.
        let saved_tabs = if restore_group_tabs {
            session_context
                .lock()
                .ok()
                .and_then(|context| {
                    context
                        .as_ref()
                        .and_then(|context| context.tabs_in_group_for(&initial_tab_id).ok())
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        for (tab_id, saved_url, saved_title) in saved_tabs {
            if tab_id == initial_tab_id {
                continue;
            }
            if let Some((browser_view, title)) = create_saved_browser_view(
                &session_context,
                &handler,
                runtime_style,
                &tab_id,
                saved_url,
                saved_title,
                &state.tab_state,
            ) {
                if !state.add_browser_view(tab_id, browser_view, &title) {
                    eprintln!("Could not restore a saved tab into the native tab strip");
                }
            } else {
                eprintln!("Could not restore saved browser tab {tab_id}");
            }
        }

        state.move_plus_to_end();
        state.window.layout();
        Some(state)
    }

    fn add_browser_view(
        &mut self,
        tab_id: String,
        browser_view: BrowserView,
        title: &str,
    ) -> bool {
        if self.tabs.iter().any(|tab| tab.tab_id == tab_id) {
            return false;
        }
        let pinned = self
            .session_context
            .lock()
            .ok()
            .and_then(|context| {
                context
                    .as_ref()
                    .map(|context| context.is_tab_pinned(&tab_id))
            })
            .unwrap_or(false);

        let mut delegate = SessionTabButtonDelegate::new(
            self.tab_state.clone(),
            TabButtonAction::Activate(tab_id.clone()),
        );
        let label = CefString::from(title);
        let Some(button) = label_button_create(Some(&mut delegate), Some(&label)) else {
            return false;
        };
        let size = Size {
            width: 110,
            height: 32,
        };
        button.set_minimum_size(Some(&size));

        let mut duplicate_delegate = SessionTabButtonDelegate::new(
            self.tab_state.clone(),
            TabButtonAction::Duplicate(tab_id.clone()),
        );
        let duplicate_text = CefString::from("⧉");
        let Some(duplicate_button) =
            label_button_create(Some(&mut duplicate_delegate), Some(&duplicate_text))
        else {
            return false;
        };
        let duplicate_size = Size {
            width: 26,
            height: 32,
        };
        duplicate_button.set_minimum_size(Some(&duplicate_size));

        let mut pin_delegate = SessionTabButtonDelegate::new(
            self.tab_state.clone(),
            TabButtonAction::TogglePinned(tab_id.clone()),
        );
        let pin_label = CefString::from(if pinned { "◆" } else { "◇" });
        let Some(pin_button) = label_button_create(Some(&mut pin_delegate), Some(&pin_label)) else {
            return false;
        };
        let pin_size = Size {
            width: 26,
            height: 32,
        };
        pin_button.set_minimum_size(Some(&pin_size));

        let mut close_delegate = SessionTabButtonDelegate::new(
            self.tab_state.clone(),
            TabButtonAction::Close(tab_id.clone()),
        );
        let close_text = CefString::from("×");
        let Some(close_button) =
            label_button_create(Some(&mut close_delegate), Some(&close_text))
        else {
            return false;
        };
        let close_size = Size {
            width: 28,
            height: 32,
        };
        close_button.set_minimum_size(Some(&close_size));

        let mut button_view = View::from(&button);
        self.strip.add_child_view(Some(&mut button_view));
        self.strip_layout.set_flex_for_view(Some(&mut button_view), 1);

        let mut duplicate_view = View::from(&duplicate_button);
        self.strip.add_child_view(Some(&mut duplicate_view));

        let mut pin_view = View::from(&pin_button);
        self.strip.add_child_view(Some(&mut pin_view));

        let mut close_view = View::from(&close_button);
        self.strip.add_child_view(Some(&mut close_view));

        let mut browser_child = View::from(&browser_view);
        self.content.add_child_view(Some(&mut browser_child));
        browser_child.set_visible(if tab_id == self.active_tab_id { 1 } else { 0 });

        self.tabs.push(WindowTabEntry {
            tab_id,
            title: title.to_owned(),
            browser_view,
            title_button: button,
            duplicate_button,
            pin_button,
            close_button,
        });
        self.move_plus_to_end();
        self.window.layout();
        true
    }

    fn move_plus_to_end(&mut self) {
        let mut plus_view = View::from(&self.plus_button);
        self.strip.remove_child_view(Some(&mut plus_view));
        self.strip.add_child_view(Some(&mut plus_view));
    }

    fn rebuild_tab_button_order(&mut self) {
        let mut plus_view = View::from(&self.plus_button);
        self.strip.remove_child_view(Some(&mut plus_view));
        for tab in &self.tabs {
            let mut title = View::from(&tab.title_button);
            let mut duplicate = View::from(&tab.duplicate_button);
            let mut pin = View::from(&tab.pin_button);
            let mut close = View::from(&tab.close_button);
            self.strip.remove_child_view(Some(&mut title));
            self.strip.remove_child_view(Some(&mut duplicate));
            self.strip.remove_child_view(Some(&mut pin));
            self.strip.remove_child_view(Some(&mut close));
        }
        for tab in &self.tabs {
            let mut title = View::from(&tab.title_button);
            let mut duplicate = View::from(&tab.duplicate_button);
            let mut pin = View::from(&tab.pin_button);
            let mut close = View::from(&tab.close_button);
            self.strip.add_child_view(Some(&mut title));
            self.strip_layout.set_flex_for_view(Some(&mut title), 1);
            self.strip.add_child_view(Some(&mut duplicate));
            self.strip.add_child_view(Some(&mut pin));
            self.strip.add_child_view(Some(&mut close));
        }
        self.strip.add_child_view(Some(&mut plus_view));
        self.window.layout();
    }

    /// Pin or unpin a tab. Pinned tabs stay at the start of the strip.
    pub(super) fn toggle_tab_pinned(&mut self, tab_id: &str) -> bool {
        let Ok(mut context_guard) = self.session_context.lock() else {
            return false;
        };
        let Some(context) = context_guard.as_mut() else {
            return false;
        };
        let was_pinned = context.is_tab_pinned(tab_id);
        if let Err(error) = context.set_tab_pinned(tab_id, !was_pinned) {
            eprintln!("Could not change pinned state for tab {tab_id}: {error}");
            return false;
        }

        // BrowserWorkspace applies a stable pinned-first partition. Mirror that
        // exact order in CEF Views before rebuilding the native button strip.
        self.tabs
            .sort_by_key(|tab| !context.is_tab_pinned(&tab.tab_id));
        for tab in &self.tabs {
            let pinned = context.is_tab_pinned(&tab.tab_id);
            let label = CefString::from(if pinned { "◆" } else { "◇" });
            tab.pin_button.set_text(Some(&label));
        }
        drop(context_guard);
        self.rebuild_tab_button_order();
        true
    }

    /// Move the active tab within its pinned or unpinned section and save the order.
    pub(super) fn move_active_tab(&mut self, direction: i32) -> bool {
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.tab_id == self.active_tab_id)
        else {
            return false;
        };
        let target_index = index as isize + direction.signum() as isize;
        if target_index < 0 || target_index >= self.tabs.len() as isize {
            return false;
        }
        let target_index = target_index as usize;
        let active_id = self.tabs[index].tab_id.clone();
        let target_id = self.tabs[target_index].tab_id.clone();

        let saved = {
            let Ok(mut context) = self.session_context.lock() else {
                return false;
            };
            let Some(context) = context.as_mut() else {
                return false;
            };
            if context.is_tab_pinned(&active_id) != context.is_tab_pinned(&target_id) {
                return false;
            }
            let Ok(group_id) = context.group_id_for_tab(&active_id) else {
                return false;
            };
            self.tabs.swap(index, target_index);
            let ordered_ids = self
                .tabs
                .iter()
                .map(|tab| tab.tab_id.clone())
                .collect::<Vec<_>>();
            match context.reorder_tabs(&group_id, &ordered_ids) {
                Ok(()) => true,
                Err(error) => {
                    self.tabs.swap(index, target_index);
                    eprintln!("Could not reorder browser tabs: {error}");
                    false
                }
            }
        };
        if saved {
            self.rebuild_tab_button_order();
            true
        } else {
            false
        }
    }

    pub(super) fn activate_tab(&mut self, tab_id: &str) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.tab_id == tab_id) else {
            return false;
        };
        self.active_tab_id = self.tabs[index].tab_id.clone();
        for tab in &self.tabs {
            let view = View::from(&tab.browser_view);
            view.set_visible(if tab.tab_id == self.active_tab_id { 1 } else { 0 });
        }
        let branded = branding::window_title(&self.tabs[index].title);
        let branded = CefString::from(branded.as_str());
        self.window.set_title(Some(&branded));
        if let Some(browser) = self.tabs[index].browser_view.browser() {
            if let Some(host) = browser.host() {
                host.set_focus(1);
            }
        }
        self.window.layout();
        true
    }

    pub(super) fn activate_relative(&mut self, direction: i32) -> bool {
        if self.tabs.len() < 2 {
            return false;
        }
        let current = self
            .tabs
            .iter()
            .position(|tab| tab.tab_id == self.active_tab_id)
            .unwrap_or(0);
        let index = (current as isize + direction as isize)
            .rem_euclid(self.tabs.len() as isize) as usize;
        let id = self.tabs[index].tab_id.clone();
        self.activate_tab(&id)
    }

    pub(super) fn activate_number(&mut self, number: u8) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        let index = if number == 9 {
            self.tabs.len() - 1
        } else {
            number.saturating_sub(1) as usize
        };
        let Some(tab) = self.tabs.get(index) else {
            return false;
        };
        let id = tab.tab_id.clone();
        self.activate_tab(&id)
    }

    pub(super) fn active_browser(&self) -> Option<Browser> {
        self.tabs
            .iter()
            .find(|tab| tab.tab_id == self.active_tab_id)
            .and_then(|tab| tab.browser_view.browser())
    }

    pub(super) fn browsers_for_window_close(&mut self, preserve_tabs: bool) -> Vec<Browser> {
        self.closing_window = preserve_tabs;
        self.tabs
            .iter()
            .filter_map(|tab| tab.browser_view.browser())
            .collect()
    }

    pub(super) fn on_title_changed(&mut self, tab_id: &str, title: &str) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.tab_id == tab_id) else {
            return;
        };
        tab.title = title.to_owned();
        let label = CefString::from(title);
        tab.title_button.set_text(Some(&label));
        let active_title = self
            .tabs
            .iter()
            .find(|tab| tab.tab_id == self.active_tab_id)
            .map(|tab| tab.title.as_str())
            .unwrap_or(title);
        let branded = branding::window_title(active_title);
        let branded = CefString::from(branded.as_str());
        self.window.set_title(Some(&branded));
        self.strip.layout();
    }

    pub(super) fn on_browser_closed(&mut self, tab_id: &str) -> Option<Window> {
        if self.closing_window {
            return None;
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.tab_id == tab_id) else {
            return None;
        };
        let removed = self.tabs.remove(index);
        let mut button = View::from(&removed.title_button);
        let mut duplicate_button = View::from(&removed.duplicate_button);
        let mut pin_button = View::from(&removed.pin_button);
        let mut close_button = View::from(&removed.close_button);
        let mut browser = View::from(&removed.browser_view);
        self.strip.remove_child_view(Some(&mut button));
        self.strip.remove_child_view(Some(&mut duplicate_button));
        self.strip.remove_child_view(Some(&mut pin_button));
        self.strip.remove_child_view(Some(&mut close_button));
        self.content.remove_child_view(Some(&mut browser));

        if let Ok(mut context) = self.session_context.lock() {
            if let Some(context) = context.as_mut() {
                if let Err(error) = context.close_tab(tab_id) {
                    eprintln!("Failed to close workspace tab {tab_id}: {error}");
                }
            }
        }
        if self.tabs.is_empty() {
            return Some(self.window.clone());
        }
        if self.active_tab_id == tab_id {
            let next = index.min(self.tabs.len() - 1);
            let next_id = self.tabs[next].tab_id.clone();
            self.activate_tab(&next_id);
        }
        self.window.layout();
        None
    }
}

fn create_saved_browser_view(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    handler: &Arc<Mutex<SessionHandler>>,
    runtime_style: RuntimeStyle,
    tab_id: &str,
    saved_url: Option<String>,
    saved_title: String,
    tab_state: &Weak<Mutex<Option<WindowTabState>>>,
) -> Option<(BrowserView, String)> {
    let (navigation_policy, mut request_context, start_page_url, url_to_load) = {
        let mut context_guard = session_context.lock().ok()?;
        let context = context_guard.as_mut()?;
        if context.is_anonymous_tab(tab_id) {
            return None;
        }
        let navigation_policy = context.navigation_policy(tab_id).ok()?;
        let request_context = context.context_for_tab(tab_id).ok()?.clone();
        let start_page_url = resources::start_page_url_with_settings(
            context.library(),
            true,
            context.settings(),
        );
        let open_start_page = context.settings().open_start_page_on_startup;
        let url_to_load = saved_url.unwrap_or_else(|| {
            if open_start_page {
                start_page_url.clone()
            } else {
                "about:blank".to_owned()
            }
        });
        (
            navigation_policy,
            request_context,
            start_page_url,
            url_to_load,
        )
    };
    let url = CefString::from(url_to_load.as_str());
    let settings = BrowserSettings::default();
    let mut client = SessionBrowserClient::new(
        handler.clone(),
        navigation_policy,
        tab_id.to_owned(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
        tab_state.clone(),
    );
    let mut view_delegate = SessionBrowserViewDelegate::new(runtime_style);
    let browser_view = browser_view_create(
        Some(&mut client),
        Some(&url),
        Some(&settings),
        None,
        Some(&mut request_context),
        Some(&mut view_delegate),
    )?;
    let title = if saved_title.trim().is_empty() {
        "Новая вкладка".to_owned()
    } else {
        saved_title
    };
    Some((browser_view, title))
}

/// Restore one persisted workspace group into its own native CEF Views window.
///
/// Unlike creating a new group tab, this reuses the saved tab identifiers and
/// profile contexts, so cookies and other session storage stay with the group.
fn open_saved_group_window(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    handler: &Arc<Mutex<SessionHandler>>,
    runtime_style: RuntimeStyle,
    group_id: &str,
    initial_tab_id: String,
    saved_url: Option<String>,
    saved_title: String,
) -> bool {
    let window_tabs = Arc::new(Mutex::new(None));
    let tab_state = Arc::downgrade(&window_tabs);
    let Some((browser_view, _title)) = create_saved_browser_view(
        session_context,
        handler,
        runtime_style,
        &initial_tab_id,
        saved_url,
        saved_title,
        &tab_state,
    ) else {
        return false;
    };

    let mut delegate = SessionWindowDelegate::new(
        RefCell::new(Some(browser_view)),
        runtime_style,
        ShowState::NORMAL,
        Some(session_context.clone()),
        Some(initial_tab_id.clone()),
        Some(window_tabs),
        Some(session_context.clone()),
        Some(handler.clone()),
        Some(initial_tab_id),
        true,
        true,
    );
    let created = window_create_top_level(Some(&mut delegate)).is_some();
    if !created {
        eprintln!("CEF could not create a window for saved group {group_id}");
    }
    created
}

pub(super) fn open_new_tab_in_window(
    tab_state: &Weak<Mutex<Option<WindowTabState>>>,
) -> bool {
    let source_tab_id = {
        let Some(cell) = tab_state.upgrade() else {
            return false;
        };
        let Ok(slot) = cell.lock() else {
            return false;
        };
        let Some(state) = slot.as_ref() else {
            return false;
        };
        state.active_tab_id.clone()
    };
    open_tab_in_window(tab_state, &source_tab_id, None)
}

/// Open an arbitrary destination as a sibling CEF BrowserView in the same window.
/// The source tab determines privacy mode, request context and group navigation policy.
pub(super) fn open_tab_in_window(
    tab_state: &Weak<Mutex<Option<WindowTabState>>>,
    source_tab_id: &str,
    initial_url: Option<String>,
) -> bool {
    let Some(cell) = tab_state.upgrade() else {
        return false;
    };
    let (session_context, handler, runtime_style) = {
        let Ok(slot) = cell.lock() else {
            return false;
        };
        let Some(state) = slot.as_ref() else {
            return false;
        };
        if !state.tabs.iter().any(|tab| tab.tab_id == source_tab_id) {
            return false;
        }
        (
            state.session_context.clone(),
            state.handler.clone(),
            state.runtime_style,
        )
    };
    let (tab_id, policy, mut request_context, start_page_url, url_to_load) = {
        let Ok(mut context) = session_context.lock() else {
            return false;
        };
        let Some(context) = context.as_mut() else {
            return false;
        };
        let anonymous = context.is_anonymous_tab(source_tab_id);
        if let Some(url) = initial_url.as_deref() {
            let Ok(parsed) = session_browser_core::core::security::parse_web_url(url) else {
                return false;
            };
            let Ok(source_policy) = context.navigation_policy(source_tab_id) else {
                return false;
            };
            let target = session_browser_core::navigation::ParsedNavigationTarget {
                scheme: parsed.scheme(),
                hostname: parsed.host_str().unwrap_or_default(),
                has_username: !parsed.username().is_empty(),
                has_password: parsed.password().is_some(),
                is_about_blank: false,
            };
            if session_browser_core::navigation::validate_navigation(
                &source_policy,
                &target,
            ).is_err() {
                return false;
            }
        }

        let tab_id = match context.create_sibling_tab(source_tab_id, anonymous) {
            Ok(id) => id,
            Err(error) => {
                eprintln!("Cannot create workspace tab: {error}");
                return false;
            }
        };
        if let Some(url) = initial_url.as_deref() {
            if let Err(error) = context.update_tab_navigation(
                &tab_id,
                Some(url.to_owned()),
                "New tab",
            ) {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot set new tab destination: {error}");
                return false;
            }
        }
        let policy = match context.navigation_policy(&tab_id) {
            Ok(policy) => policy,
            Err(_error) => {
                let _ = context.close_tab(&tab_id);
                return false;
            }
        };
        let request_context = match context.context_for_tab(&tab_id) {
            Ok(value) => value.clone(),
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                return false;
            }
        };
        let start_page_url = resources::start_page_url_with_settings(
            context.library(),
            !anonymous,
            context.settings(),
        );
        let url_to_load = initial_url.unwrap_or_else(|| start_page_url.clone());
        (tab_id, policy, request_context, start_page_url, url_to_load)
    };

    let url = CefString::from(url_to_load.as_str());
    let settings = BrowserSettings::default();
    let mut client = SessionBrowserClient::new(
        handler,
        policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
        Arc::downgrade(&cell),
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
        if let Ok(mut context) = session_context.lock() {
            if let Some(context) = context.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        return false;
    };

    let Ok(mut slot) = cell.lock() else {
        if let Ok(mut context) = session_context.lock() {
            if let Some(context) = context.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        return false;
    };
    let Some(state) = slot.as_mut() else {
        drop(slot);
        if let Ok(mut context) = session_context.lock() {
            if let Some(context) = context.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        return false;
    };
    if !state.add_browser_view(tab_id.clone(), browser_view, "Новая вкладка") {
        drop(slot);
        if let Ok(mut context) = session_context.lock() {
            if let Some(context) = context.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        return false;
    }
    state.activate_tab(&tab_id);
    true
}

pub(super) fn activate_tab_in_window(
    tab_state: &Weak<Mutex<Option<WindowTabState>>>,
    direction: Option<i32>,
    number: Option<u8>,
) -> bool {
    let Some(cell) = tab_state.upgrade() else {
        return false;
    };
    let Ok(mut slot) = cell.lock() else {
        return false;
    };
    let Some(state) = slot.as_mut() else {
        return false;
    };
    if let Some(direction) = direction {
        state.activate_relative(direction)
    } else if let Some(number) = number {
        state.activate_number(number)
    } else {
        false
    }
}

pub(super) fn move_active_tab_in_window(
    tab_state: &Weak<Mutex<Option<WindowTabState>>>,
    direction: i32,
) -> bool {
    let Some(cell) = tab_state.upgrade() else {
        return false;
    };
    let Ok(mut slot) = cell.lock() else {
        return false;
    };
    let Some(state) = slot.as_mut() else {
        return false;
    };
    state.move_active_tab(direction)
}

pub(super) fn close_active_tab_in_window(
    tab_state: &Weak<Mutex<Option<WindowTabState>>>,
) -> bool {
    let Some(cell) = tab_state.upgrade() else {
        return false;
    };
    let browser = {
        let Ok(slot) = cell.lock() else {
            return false;
        };
        let Some(state) = slot.as_ref() else {
            return false;
        };
        state.active_browser()
    };
    let Some(browser) = browser else {
        return false;
    };
    let Some(host) = browser.host() else {
        return false;
    };
    host.try_close_browser();
    true
}

pub(super) fn reopen_closed_tab_in_window(
    tab_state: &Weak<Mutex<Option<WindowTabState>>>,
) -> bool {
    let Some(cell) = tab_state.upgrade() else {
        return false;
    };
    let (session_context, handler, runtime_style) = {
        let Ok(slot) = cell.lock() else {
            return false;
        };
        let Some(state) = slot.as_ref() else {
            return false;
        };
        (
            state.session_context.clone(),
            state.handler.clone(),
            state.runtime_style,
        )
    };
    let (tab_id, policy, mut request_context, start_page_url, url_to_load) = {
        let Ok(mut context) = session_context.lock() else {
            return false;
        };
        let Some(context) = context.as_mut() else {
            return false;
        };
        let Ok(Some(tab_id)) = context.reopen_last_closed_tab() else {
            return false;
        };
        let Ok(policy) = context.navigation_policy(&tab_id) else {
            let _ = context.close_tab(&tab_id);
            return false;
        };
        let request_context = match context.context_for_tab(&tab_id) {
            Ok(request_context) => request_context.clone(),
            Err(error) => {
                let _ = context.close_tab(&tab_id);
                eprintln!("Cannot recreate the closed tab profile: {error}");
                return false;
            }
        };
        let start_page_url = resources::start_page_url_with_settings(
            context.library(),
            true,
            context.settings(),
        );
        let url_to_load = context
            .tab_url(&tab_id)
            .map(str::to_owned)
            .unwrap_or_else(|| start_page_url.clone());
        (tab_id, policy, request_context, start_page_url, url_to_load)
    };
    let url = CefString::from(url_to_load.as_str());
    let settings = BrowserSettings::default();
    let mut client = SessionBrowserClient::new(
        handler,
        policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
        Arc::downgrade(&cell),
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
        if let Ok(mut context) = session_context.lock() {
            if let Some(context) = context.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        return false;
    };
    let Ok(mut slot) = cell.lock() else {
        return false;
    };
    let Some(state) = slot.as_mut() else {
        return false;
    };
    if !state.add_browser_view(tab_id.clone(), browser_view, "Восстановленная вкладка") {
        drop(slot);
        if let Ok(mut context) = session_context.lock() {
            if let Some(context) = context.as_mut() {
                let _ = context.close_tab(&tab_id);
            }
        }
        return false;
    }
    state.activate_tab(&tab_id);
    true
}

wrap_window_delegate! {
    struct SessionWindowDelegate {
        browser_view: RefCell<Option<BrowserView>>,
        runtime_style: RuntimeStyle,
        initial_show_state: ShowState,
        close_tab_context: Option<Arc<Mutex<Option<SessionContext>>>>,
        close_tab_id: Option<String>,
        window_tabs: Option<Arc<Mutex<Option<WindowTabState>>>>,
        tab_session_context: Option<Arc<Mutex<Option<SessionContext>>>>,
        tab_handler: Option<Arc<Mutex<SessionHandler>>>,
        initial_tab_id: Option<String>,
        restore_group_tabs: bool,
        preserve_tabs_on_close: bool,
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
            let browser_view = self.browser_view.borrow();
            let Some(window) = window else {
                return;
            };
            let Some(browser_view) = browser_view.as_ref() else {
                return;
            };
            let mut initialized_tab_strip = false;
            if let (
                Some(window_tabs),
                Some(session_context),
                Some(handler),
                Some(initial_tab_id),
            ) = (
                &self.window_tabs,
                &self.tab_session_context,
                &self.tab_handler,
                &self.initial_tab_id,
            ) {
                if let Some(state) = WindowTabState::create(
                    window,
                    browser_view.clone(),
                    initial_tab_id.clone(),
                    session_context.clone(),
                    handler.clone(),
                    self.runtime_style,
                    self.restore_group_tabs,
                    Arc::downgrade(window_tabs),
                ) {
                    if let Ok(mut slot) = window_tabs.lock() {
                        *slot = Some(state);
                        initialized_tab_strip = true;
                    }
                }
            }
            if !initialized_tab_strip {
                let mut view = View::from(browser_view);
                window.add_child_view(Some(&mut view));
            }

            let initial_title = CefString::from(branding::PRODUCT_TITLE);
            window.set_title(Some(&initial_title));

            if self.initial_show_state != ShowState::HIDDEN {
                window.show();
            }
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            let had_tab_state = if let Some(window_tabs) = &self.window_tabs {
                if let Ok(mut slot) = window_tabs.lock() {
                    let had_state = slot.is_some();
                    *slot = None;
                    had_state
                } else {
                    false
                }
            } else {
                false
            };
            let mut browser_view = self.browser_view.borrow_mut();
            *browser_view = None;
            drop(browser_view);

            if !had_tab_state {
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
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            if let Some(window_tabs) = &self.window_tabs {
                if let Ok(mut slot) = window_tabs.lock() {
                    if let Some(state) = slot.as_mut() {
                        let browsers = state.browsers_for_window_close(self.preserve_tabs_on_close);
                        drop(slot);
                        let mut can_close = 1;
                        for browser in browsers {
                            if let Some(host) = browser.host() {
                                can_close &= host.try_close_browser();
                            }
                        }
                        return can_close;
                    }
                }
            }
            let browser_view = self.browser_view.borrow();
            let Some(browser_view) = browser_view.as_ref() else {
                return 1;
            };
            if let Some(browser) = browser_view.browser() {
                browser.host().map_or(1, |host| host.try_close_browser())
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
                None,
                None,
                None,
                None,
                false,
                false,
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
                start_page_settings,
                other_saved_groups,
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
                let start_page_settings = session_context.settings().clone();
                let active_group_id = session_context
                    .workspace()
                    .groups()
                    .iter()
                    .find(|group| group.tabs.iter().any(|tab| tab.identity.id == active_tab_id))
                    .map(|group| group.id.clone());
                let other_saved_groups = session_context
                    .workspace()
                    .groups()
                    .iter()
                    .filter(|group| Some(group.id.as_str()) != active_group_id.as_deref())
                    .filter_map(|group| {
                        group.tabs.first().map(|tab| (
                            group.id.clone(),
                            tab.identity.id.clone(),
                            tab.url.clone(),
                            tab.title.clone(),
                        ))
                    })
                    .collect::<Vec<_>>();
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
                    start_page_settings,
                    other_saved_groups,
                )
            };

            // One shared browser lifecycle handler serves all CEF clients and
            // flushes durable state after the final browser window closes.
            let handler = SessionHandler::new(use_alloy_style, self.session_context.clone());
            let window_tabs = Arc::new(Mutex::new(None));
            let internal_start_page_url =
                resources::start_page_url_with_settings(&library, !anonymous_tab, &start_page_settings);
            let mut client = self
                .client_for_tab(
                    &active_tab_id,
                    &internal_start_page_url,
                    Arc::downgrade(&window_tabs),
                )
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
                    Some(window_tabs),
                    Some(self.session_context.clone()),
                    Some(handler.clone()),
                    Some(active_tab_id),
                    true,
                    true,
                );
                window_create_top_level(Some(&mut delegate));

                // Restore every other saved workspace group in its own native
                // window. Each group gets a fresh BrowserView strip but reuses
                // its existing tab IDs, profile partitions, URLs and ordering.
                for (group_id, tab_id, saved_url, saved_title) in other_saved_groups {
                    if !open_saved_group_window(
                        &self.session_context,
                        &handler,
                        runtime_style,
                        &group_id,
                        tab_id,
                        saved_url,
                        saved_title,
                    ) {
                        eprintln!("Could not restore saved workspace group {group_id}");
                    }
                }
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
        let start_page_url = resources::start_page_url_with_settings(context.library(), !anonymous, context.settings());
        let url_to_load = initial_url.unwrap_or_else(|| start_page_url.clone());
        (tab_id, navigation_policy, request_context, start_page_url, url_to_load)
    };

    let url = CefString::from(url_to_load.as_str());
    let settings = BrowserSettings::default();
    let window_tabs = Arc::new(Mutex::new(None));
    let mut client = SessionBrowserClient::new(
        handler.clone(),
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
        Arc::downgrade(&window_tabs),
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
        Some(window_tabs),
        Some(session_context.clone()),
        Some(handler),
        Some(tab_id.clone()),
        false,
        false,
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
        let start_page_url = resources::start_page_url_with_settings(context.library(), true, context.settings());
        (group_id, tab_id, navigation_policy, request_context, start_page_url)
    };

    let url = CefString::from(initial_url);
    let settings = BrowserSettings::default();
    let window_tabs = Arc::new(Mutex::new(None));
    let mut client = SessionBrowserClient::new(
        handler.clone(),
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
        Arc::downgrade(&window_tabs),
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
        Some(window_tabs),
        Some(session_context.clone()),
        Some(handler),
        Some(tab_id.clone()),
        false,
        false,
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
        let start_page_url = resources::start_page_url_with_settings(context.library(), true, context.settings());
        (tab_id, navigation_policy, request_context, start_page_url)
    };

    let url = CefString::from(start_page_url.as_str());
    let settings = BrowserSettings::default();
    let window_tabs = Arc::new(Mutex::new(None));
    let mut client = SessionBrowserClient::new(
        handler.clone(),
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
        Arc::downgrade(&window_tabs),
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
        Some(window_tabs),
        Some(session_context.clone()),
        Some(handler),
        Some(tab_id.clone()),
        true,
        false,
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
        let start_page_url = resources::start_page_url_with_settings(context.library(), true, context.settings());
        let url_to_load = context
            .tab_url(&tab_id)
            .map(str::to_owned)
            .unwrap_or_else(|| start_page_url.clone());
        (tab_id, navigation_policy, request_context, start_page_url, url_to_load)
    };

    let url = CefString::from(url_to_load.as_str());
    let settings = BrowserSettings::default();
    let window_tabs = Arc::new(Mutex::new(None));
    let mut client = SessionBrowserClient::new(
        handler.clone(),
        navigation_policy,
        tab_id.clone(),
        start_page_url,
        session_context.clone(),
        Arc::new(Mutex::new(std::collections::HashSet::new())),
        Arc::downgrade(&window_tabs),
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
        Some(window_tabs),
        Some(session_context.clone()),
        Some(handler),
        Some(tab_id.clone()),
        false,
        false,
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
    fn client_for_tab(
        &self,
        tab_id: &str,
        start_page_url: &str,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
    ) -> Option<Client> {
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
            tab_state,
        ))
    }
}
