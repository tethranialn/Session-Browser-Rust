use cef::*;
use std::{collections::HashSet, sync::{Arc, Mutex}};
use session_browser_core::navigation::{
    GroupNavigationPolicy, ParsedNavigationTarget, validate_navigation,
};

wrap_request_handler! {
    pub(super) struct SessionNavigationRequestHandler {
        navigation_policy: GroupNavigationPolicy,
        start_page_url: String,
        internal_pages: Arc<Mutex<HashSet<String>>>,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let Some(request) = request else {
                return 1;
            };

            let url = CefString::from(&request.url()).to_string();

            // Allow the one bundled application page. All external top-level
            // navigation is validated against the owning tab's group policy.
            if url == self.start_page_url {
                return 0;
            }

            // App-generated data pages stay allowlisted for this tab so refresh
            // and back/forward navigation continue to work. Registration remains
            // private to the client and is bounded by the keyboard handler.
            if let Ok(internal_pages) = self.internal_pages.lock() {
                if internal_pages.contains(&url) {
                    return 0;
                }
            }

            let url_string = CefString::from(url.as_str());
            let mut parts = Urlparts::default();
            if parse_url(Some(&url_string), Some(&mut parts)) == 0 {
                return 1;
            }

            let scheme = parts.scheme.to_string();
            let hostname = parts.host.to_string();
            let username = parts.username.to_string();
            let password = parts.password.to_string();
            let target = ParsedNavigationTarget {
                scheme: &scheme,
                hostname: &hostname,
                has_username: !username.is_empty(),
                has_password: !password.is_empty(),
                is_about_blank: url == "about:blank",
            };

            if validate_navigation(&self.navigation_policy, &target).is_err() {
                1
            } else {
                0
            }
        }
    }
}
