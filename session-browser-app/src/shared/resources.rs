use cef::*;

pub const IDI_CEFSIMPLE: u16 = 120;
pub const IDI_SMALL: u16 = 121;

/// Build the bundled start page as a data URI so the app does not depend on
/// a remote website being available during first launch.
pub fn start_page_url() -> String {
    let html = include_str!("../../resources/home.html");
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}
