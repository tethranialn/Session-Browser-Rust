use cef::*;

/// Build the bundled offline start page as a data URI.
pub fn start_page_url() -> String {
    let template = include_str!("../../../resources/home.html");
    let stylesheet = include_str!("../../../resources/home.css");
    let html = template.replace(
        "<!-- session-browser-css -->",
        &format!("<style>{stylesheet}</style>"),
    );
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}
