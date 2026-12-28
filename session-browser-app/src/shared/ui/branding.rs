//! Visible identity for the native Rust edition.
pub const PRODUCT_TITLE: &str = "{session::browser} [R]";

/// Keep the app identity visible after the current page title in the OS title bar.
pub fn window_title(page_title: &str) -> String {
    let page_title = page_title.trim();
    if page_title.is_empty() || page_title == PRODUCT_TITLE {
        return PRODUCT_TITLE.to_owned();
    }

    if page_title.ends_with(PRODUCT_TITLE) {
        page_title.to_owned()
    } else {
        format!("{page_title} — {PRODUCT_TITLE}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_titles_always_end_with_the_rust_product_identity() {
        assert_eq!(
            window_title("Example page"),
            "Example page — {session::browser} [R]"
        );
        assert_eq!(window_title(""), PRODUCT_TITLE);
        assert_eq!(window_title("{session::browser} [R]"), PRODUCT_TITLE);
    }

    #[test]
    fn product_identity_is_not_appended_twice() {
        let title = "Example — {session::browser} [R]";
        assert_eq!(window_title(title), title);
    }
}
