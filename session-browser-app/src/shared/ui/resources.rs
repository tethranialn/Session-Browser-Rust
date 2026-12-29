use cef::*;
use session_browser_core::library::BrowserLibrary;

const MAX_START_PAGE_BOOKMARKS: usize = 12;
const MAX_START_PAGE_HISTORY: usize = 8;

/// Build a browser-owned offline start page with the current profile library.
/// Anonymous tabs can see bookmarks but never receive regular browsing history.
pub fn start_page_url(library: &BrowserLibrary, show_history: bool) -> String {
    let html = start_page_html(library, show_history);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

fn start_page_html(library: &BrowserLibrary, show_history: bool) -> String {
    let template = include_str!("../../../resources/home.html");
    let stylesheet = include_str!("../../../resources/home.css");
    let bookmarks = if library.bookmarks.as_slice().is_empty() {
        "<p class=\"library-empty\">Здесь появятся сохранённые страницы.</p>".to_owned()
    } else {
        library
            .bookmarks
            .as_slice()
            .iter()
            .take(MAX_START_PAGE_BOOKMARKS)
            .map(|bookmark| render_library_link(&bookmark.url, &bookmark.title))
            .collect::<String>()
    };

    let history = if !show_history {
        "<p class=\"library-empty\">История скрыта в анонимной вкладке.</p>".to_owned()
    } else if library.history.as_slice().is_empty() {
        "<p class=\"library-empty\">Недавно открытых страниц пока нет.</p>".to_owned()
    } else {
        library
            .history
            .as_slice()
            .iter()
            .take(MAX_START_PAGE_HISTORY)
            .map(|entry| render_library_link(&entry.url, &entry.title))
            .collect::<String>()
    };

    template
        .replace(
            "<!-- session-browser-css -->",
            &format!("<style>{stylesheet}</style>"),
        )
        .replace("<!-- session-browser-bookmarks -->", &bookmarks)
        .replace("<!-- session-browser-history -->", &history)
}

fn render_library_link(url: &str, title: &str) -> String {
    let label = if title.trim().is_empty() {
        url
    } else {
        title
    };
    format!(
        "<a class=\"library-tile\" href=\"{}\"><strong>{}</strong><small>{}</small></a>",
        escape_html(url),
        escape_html(label),
        escape_html(url),
    )
}

fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use session_browser_core::data::Bookmark;

    #[test]
    fn start_page_renders_bookmarks_and_recent_history_as_escaped_links() {
        let mut library = BrowserLibrary::default();
        library
            .bookmarks
            .add(Bookmark {
                id: "bookmark_one".into(),
                title: "<b>Saved & useful</b>".into(),
                url: "https://example.com/?a=1&b=2".into(),
                folder: None,
            })
            .unwrap();
        library
            .history
            .record("https://recent.example/", "Recent page", 10)
            .unwrap();

        let html = start_page_html(&library, true);
        assert!(html.contains("href=\"https://example.com/?a=1&amp;b=2\""));
        assert!(html.contains("&lt;b&gt;Saved &amp; useful&lt;/b&gt;"));
        assert!(html.contains("Recent page"));
        assert!(html.contains("href=\"https://recent.example/\""));
    }

    #[test]
    fn anonymous_start_page_keeps_bookmarks_but_hides_regular_history() {
        let mut library = BrowserLibrary::default();
        library
            .bookmarks
            .add(Bookmark {
                id: "bookmark_one".into(),
                title: "Saved".into(),
                url: "https://example.com/".into(),
                folder: None,
            })
            .unwrap();
        library
            .history
            .record("https://private.example/", "Regular history", 10)
            .unwrap();

        let html = start_page_html(&library, false);
        assert!(html.contains("Saved"));
        assert!(html.contains("История скрыта в анонимной вкладке."));
        assert!(!html.contains("Regular history"));
        assert!(!html.contains("private.example"));
    }

    #[test]
    fn empty_library_has_helpful_placeholders() {
        let html = start_page_html(&BrowserLibrary::default(), true);
        assert!(html.contains("Здесь появятся сохранённые страницы."));
        assert!(html.contains("Недавно открытых страниц пока нет."));
    }

    #[test]
    fn html_escaping_handles_all_attribute_and_text_delimiters() {
        assert_eq!(
            escape_html("<tag a='b' c=\"d\">&"),
            "&lt;tag a=&#39;b&#39; c=&quot;d&quot;&gt;&amp;"
        );
    }
}
