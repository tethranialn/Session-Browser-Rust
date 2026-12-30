use super::handler::SessionHandler;
use cef::*;
use std::sync::{Arc, Mutex, Weak};
use crate::shared::application::WindowTabState;

wrap_life_span_handler! {
    pub(super) struct SessionLifecycleHandler {
        inner: Arc<Mutex<SessionHandler>>,
        tab_id: String,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let mut inner = self.inner.lock().expect("Failed to lock inner");
            inner.on_after_created(browser);
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            let mut inner = self.inner.lock().expect("Failed to lock inner");
            inner.do_close(browser).into()
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            {
                let mut inner = self.inner.lock().expect("Failed to lock inner");
                inner.on_before_close(browser);
            }
            let close_window = self.tab_state.upgrade().and_then(|cell| {
                let Ok(mut slot) = cell.lock() else {
                    return None;
                };
                slot.as_mut()
                    .and_then(|state| state.on_browser_closed(&self.tab_id))
            });
            // Closing a top-level Views window can synchronously re-enter CEF.
            // Release the tab-state mutex before asking the window to close.
            if let Some(window) = close_window {
                window.close();
            }
        }
    }
}
