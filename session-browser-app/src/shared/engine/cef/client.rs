use super::{
    display::SessionDisplayHandler, handler::SessionHandler, lifecycle::SessionLifecycleHandler,
    load::SessionLoadHandler, navigation::SessionNavigationRequestHandler,
};
use cef::*;
use session_browser_core::navigation::GroupNavigationPolicy;
use std::sync::{Arc, Mutex};

wrap_client! {
    pub struct SessionBrowserClient {
        inner: Arc<Mutex<SessionHandler>>,
        navigation_policy: GroupNavigationPolicy,
        tab_id: String,
    }

    impl Client {
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(SessionNavigationRequestHandler::new(
                self.navigation_policy.clone(),
            ))
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(SessionDisplayHandler::new(
                self.inner.clone(),
                self.tab_id.clone(),
            ))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(SessionLifecycleHandler::new(self.inner.clone()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(SessionLoadHandler::new(self.inner.clone()))
        }
    }
}
