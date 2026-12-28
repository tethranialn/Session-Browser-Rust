use cef::*;
use super::handler::SessionHandler;
use std::sync::{Arc, Mutex};

wrap_task! {
    pub(super) struct ShowBrowserWindowTask {
        inner: Arc<Mutex<SessionHandler>>,
    }

    impl Task {
        fn execute(&self) {
            debug_assert_ne!(currently_on(ThreadId::UI), 0);

            let mut inner = self.inner.lock().expect("Failed to lock inner");
            inner.show_main_window();
        }
    }
}

wrap_task! {
    pub(super) struct CloseBrowserWindowsTask {
        inner: Arc<Mutex<SessionHandler>>,
        force_close: bool,
    }

    impl Task {
        fn execute(&self) {
            debug_assert_ne!(currently_on(ThreadId::UI), 0);

            let mut inner = self.inner.lock().expect("Failed to lock inner");
            inner.close_all_browsers(self.force_close);
        }
    }
}
