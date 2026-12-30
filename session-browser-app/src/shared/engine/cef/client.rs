use super::{
    context_menu::SessionContextMenuHandler, display::SessionDisplayHandler,
    download::SessionDownloadHandler, handler::SessionHandler, keyboard::SessionKeyboardHandler,
    lifecycle::SessionLifecycleHandler, permission::SessionPermissionHandler,
    load::SessionLoadHandler, navigation::SessionNavigationRequestHandler,
};
use cef::*;
use session_browser_core::navigation::GroupNavigationPolicy;
use crate::shared::{application::WindowTabState, sessions::SessionContext};
use std::{collections::HashSet, sync::{Arc, Mutex, Weak}};

wrap_client! {
    pub struct SessionBrowserClient {
        inner: Arc<Mutex<SessionHandler>>,
        navigation_policy: GroupNavigationPolicy,
        tab_id: String,
        start_page_url: String,
        session_context: Arc<Mutex<Option<SessionContext>>>,
        internal_pages: Arc<Mutex<HashSet<String>>>,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
    }

    impl Client {
        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(SessionPermissionHandler::new(
                self.session_context.clone(),
                self.tab_id.clone(),
            ))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(SessionNavigationRequestHandler::new(
                self.navigation_policy.clone(),
                self.start_page_url.clone(),
                self.internal_pages.clone(),
                self.session_context.clone(),
                self.inner.clone(),
                self.tab_id.clone(),
            ))
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(SessionDownloadHandler::new(
                self.inner.clone(),
                self.tab_id.clone(),
                Arc::new(Mutex::new(Default::default())),
            ))
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(SessionDisplayHandler::new(
                self.inner.clone(),
                self.tab_id.clone(),
                self.tab_state.clone(),
                self.session_context.clone(),
            ))
        }

        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(SessionContextMenuHandler::new(
                self.session_context.clone(),
                self.tab_id.clone(),
                self.inner.clone(),
                self.internal_pages.clone(),
                self.tab_state.clone(),
            ))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(SessionLifecycleHandler::new(
                self.inner.clone(),
                self.tab_id.clone(),
                self.tab_state.clone(),
            ))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(SessionLoadHandler::new(self.inner.clone()))
        }

        fn input_handler(&self) -> Option<InputHandler> {
            Some(SessionKeyboardHandler::new(
                self.session_context.clone(),
                self.tab_id.clone(),
                self.start_page_url.clone(),
                self.internal_pages.clone(),
                self.inner.clone(),
                self.tab_state.clone(),
            ))
        }
    }
}
