use super::handler::SessionHandler;
use cef::*;
use std::sync::{Arc, Mutex, Weak};
use crate::shared::application::WindowTabState;

wrap_display_handler! {
    pub(super) struct SessionDisplayHandler {
        inner: Arc<Mutex<SessionHandler>>,
        tab_id: String,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            let mut inner = self.inner.lock().expect("Failed to lock inner");
            inner.on_address_change(frame, url, &self.tab_id);
        }

        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title_text = title.map(CefString::from).map(|value| value.to_string());
            {
                let mut inner = self.inner.lock().expect("Failed to lock inner");
                inner.on_title_change(browser, title, &self.tab_id);
            }
            if let (Some(cell), Some(title)) = (self.tab_state.upgrade(), title_text) {
                if let Ok(mut slot) = cell.lock() {
                    if let Some(state) = slot.as_mut() {
                        state.on_title_changed(&self.tab_id, &title);
                    }
                }
            }
        }
    }
}
