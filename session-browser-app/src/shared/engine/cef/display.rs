use cef::*;
use super::handler::SessionHandler;
use std::sync::{Arc, Mutex};

wrap_display_handler! {
    pub(super) struct SessionDisplayHandler {
        inner: Arc<Mutex<SessionHandler>>,
    }

    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            let mut inner = self.inner.lock().expect("Failed to lock inner");
            inner.on_title_change(browser, title);
        }
    }
}

