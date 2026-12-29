use cef::*;
use session_browser_core::{data::{DownloadRecord, DownloadStatus}, library::BrowserLibrary};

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

/// Build a browser-owned download library page. Anonymous sessions deliberately
/// receive an empty view rather than metadata belonging to the regular profile.
pub fn downloads_page_url(downloads: &[DownloadRecord], show_downloads: bool) -> String {
    let html = downloads_page_html(downloads, show_downloads);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

fn downloads_page_html(downloads: &[DownloadRecord], show_downloads: bool) -> String {
    let rows = if !show_downloads {
        "<p class=\"empty\">Загрузки скрыты в анонимной вкладке.</p>".to_owned()
    } else if downloads.is_empty() {
        "<p class=\"empty\">Загрузок пока нет.</p>".to_owned()
    } else {
        downloads.iter().rev().take(100).map(render_download).collect::<String>()
    };

    format!(r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Загрузки — {{session::browser}} [R]</title>
<style>
:root {{ color-scheme: dark; font-family: Segoe UI, sans-serif; background: #11131a; color: #eef0f7; }}
body {{ max-width: 920px; margin: 48px auto; padding: 0 24px; }}
h1 {{ font-size: 30px; margin-bottom: 8px; }}
.subtitle {{ color: #a7adbf; margin-bottom: 28px; }}
.download {{ padding: 18px 20px; margin: 12px 0; border: 1px solid #343949; border-radius: 12px; background: #1b1f2a; }}
.file {{ font-size: 16px; font-weight: 600; overflow-wrap: anywhere; }}
.source {{ display: block; margin-top: 7px; color: #a7adbf; font-size: 13px; overflow-wrap: anywhere; }}
.meta {{ display: flex; justify-content: space-between; gap: 16px; margin-top: 12px; color: #a7adbf; font-size: 13px; }}
.status {{ color: #b7c5ff; }}
progress {{ width: 100%; height: 7px; margin-top: 12px; }}
.empty {{ padding: 24px; color: #b8bdcb; background: #1b1f2a; border-radius: 12px; }}
</style>
</head>
<body>
<h1>Загрузки</h1>
<p class="subtitle">Файлы сохраняются в отдельной папке профиля Session Browser.</p>
{rows}
</body>
</html>"#)
}

fn render_download(record: &DownloadRecord) -> String {
    let status = match record.status {
        DownloadStatus::InProgress => "Загружается",
        DownloadStatus::Completed => "Завершено",
        DownloadStatus::Failed => "Ошибка",
        DownloadStatus::Cancelled => "Отменено",
    };
    let received = format_bytes(record.received_bytes);
    let total = record.total_bytes.map(format_bytes).unwrap_or_else(|| "—".to_owned());
    let progress = record.progress().map(|value| (value * 100.0).round() as u32);
    let progress_markup = if record.status == DownloadStatus::InProgress {
        match progress {
            Some(percent) => format!("<progress max=\"100\" value=\"{percent}\"></progress>"),
            None => "<progress></progress>".to_owned(),
        }
    } else {
        String::new()
    };

    format!(
        "<article class=\"download\"><div class=\"file\">{}</div><span class=\"source\">{}</span><div class=\"meta\"><span class=\"status\">{status}</span><span>{received} / {total}</span></div>{progress_markup}</article>",
        escape_html(&record.file_name),
        escape_html(&record.url),
    )
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["Б", "КБ", "МБ", "ГБ"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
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
    use session_browser_core::data::{Bookmark, DownloadRecord, DownloadStatus};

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
    fn downloads_page_renders_safe_names_status_and_progress() {
        let downloads = vec![DownloadRecord {
            id: "download_one".into(),
            url: "https://example.com/report?name=<unsafe>".into(),
            file_name: "<report>.pdf".into(),
            received_bytes: 512,
            total_bytes: Some(1024),
            status: DownloadStatus::InProgress,
        }];
        let html = downloads_page_html(&downloads, true);
        assert!(html.contains("&lt;report&gt;.pdf"));
        assert!(html.contains("https://example.com/report?name=&lt;unsafe&gt;"));
        assert!(html.contains("Загружается"));
        assert!(html.contains("value=\"50\""));
        assert!(html.contains("512 Б / 1.0 КБ"));
    }

    #[test]
    fn anonymous_downloads_page_never_renders_regular_profile_records() {
        let downloads = vec![DownloadRecord {
            id: "download_private".into(),
            url: "https://private.example/secret".into(),
            file_name: "secret.pdf".into(),
            received_bytes: 100,
            total_bytes: Some(100),
            status: DownloadStatus::Completed,
        }];
        let html = downloads_page_html(&downloads, false);
        assert!(html.contains("Загрузки скрыты в анонимной вкладке."));
        assert!(!html.contains("private.example"));
        assert!(!html.contains("secret.pdf"));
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
