use crate::shared::{
    sessions::SessionContext,
    storage::application_data_dir,
    ui::resources,
};
use cef::*;
use session_browser_core::{
    data::{downloads::sanitize_download_file_name, DownloadStatus},
    navigation::{GroupNavigationPolicy, ParsedNavigationTarget, validate_navigation},
};
use std::{
    collections::HashSet,
    error::Error,
    fs,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

wrap_request_handler! {
    pub(super) struct SessionNavigationRequestHandler {
        navigation_policy: GroupNavigationPolicy,
        start_page_url: String,
        internal_pages: Arc<Mutex<HashSet<String>>>,
        session_context: Arc<Mutex<Option<SessionContext>>>,
        tab_id: String,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let Some(request) = request else {
                return 1;
            };

            let url = CefString::from(&request.url()).to_string();

            if let Some((download_id, reveal)) = parse_download_action(&url) {
                let source_is_registered = frame.as_ref().is_some_and(|frame| {
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages.lock().is_ok_and(|pages| {
                        is_authorized_action_source(
                            &source_url,
                            frame.is_main() != 0,
                            user_gesture != 0,
                            &pages,
                        )
                    })
                });
                if source_is_registered {
                    if let Err(error) = open_download_action(
                        &self.session_context,
                        &self.tab_id,
                        download_id,
                        reveal,
                    ) {
                        eprintln!("Could not open downloaded file: {error}");
                    }
                }
                // Never let the browser navigate to this browser-internal command host.
                return 1;
            }

            if let Some(action) = parse_library_action(&url) {
                let source_is_registered = frame.as_ref().is_some_and(|frame| {
                    if frame.is_main() == 0 || user_gesture == 0 {
                        return false;
                    }
                    let source_url = CefString::from(&frame.url()).to_string();
                    self.internal_pages
                        .lock()
                        .is_ok_and(|pages| pages.contains(&source_url))
                });
                if source_is_registered {
                    match apply_library_action(&self.session_context, &self.tab_id, action) {
                        Ok(page_url) => {
                            if let Ok(mut pages) = self.internal_pages.lock() {
                                if pages.len() >= 8 && !pages.contains(&page_url) {
                                    pages.clear();
                                }
                                pages.insert(page_url.clone());
                            }
                            if let Some(frame) = frame {
                                let page_url = CefString::from(page_url.as_str());
                                frame.load_url(Some(&page_url));
                            }
                        }
                        Err(error) => {
                            eprintln!("Could not update browser library: {error}");
                        }
                    }
                }
                return 1;
            }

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


const DOWNLOAD_ACTION_PREFIX: &str = "https://session-browser.invalid/downloads/";

fn parse_download_action(url: &str) -> Option<(&str, bool)> {
    let action = url.strip_prefix(DOWNLOAD_ACTION_PREFIX)?;
    let (kind, id) = action.split_once('/')?;
    if id.is_empty()
        || id.contains('/')
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    match kind {
        "open" => Some((id, false)),
        "reveal" => Some((id, true)),
        _ => None,
    }
}

fn open_download_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    download_id: &str,
    reveal: bool,
) -> Result<(), Box<dyn Error>> {
    let record = {
        let context_guard = session_context
            .lock()
            .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
        let context = context_guard
            .as_ref()
            .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;
        if context.is_anonymous_tab(tab_id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "anonymous tabs cannot access regular-profile downloads",
            ).into());
        }
        context
            .library()
            .downloads
            .as_slice()
            .iter()
            .find(|record| record.id == download_id && record.status == DownloadStatus::Completed)
            .cloned()
            .ok_or_else(|| std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "completed download record was not found",
            ))?
    };

    let downloads_dir = fs::canonicalize(application_data_dir()?.join("Downloads"))?;
    if sanitize_download_file_name(&record.file_name) != record.file_name {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "download file name failed validation",
        ).into());
    }
    let file_path = downloads_dir.join(&record.file_name);
    let metadata = fs::symlink_metadata(&file_path)?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "download destination is not a regular file",
        ).into());
    }
    let file_path = fs::canonicalize(file_path)?;
    if !file_path.starts_with(&downloads_dir) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "download destination escaped the download directory",
        ).into());
    }

    launch_file_action(&file_path, reveal)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn launch_file_action(file_path: &Path, reveal: bool) -> std::io::Result<()> {
    let mut command = Command::new("explorer.exe");
    if reveal {
        command.arg(format!("/select,{}", file_path.display()));
    } else {
        command.arg(file_path);
    }
    command.spawn().map(|_| ())
}

#[cfg(target_os = "macos")]
fn launch_file_action(file_path: &Path, reveal: bool) -> std::io::Result<()> {
    let mut command = Command::new("open");
    if reveal {
        command.arg("-R");
    }
    command.arg(file_path).spawn().map(|_| ())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch_file_action(file_path: &Path, reveal: bool) -> std::io::Result<()> {
    let target: &Path = if reveal {
        file_path.parent().unwrap_or_else(|| Path::new("."))
    } else {
        file_path
    };
    Command::new("xdg-open").arg(target).spawn().map(|_| ())
}

#[cfg(test)]
mod download_action_tests {
    use super::*;

    #[test]
    fn only_registered_internal_pages_can_issue_library_mutations() {
        let pages = HashSet::from([
            "data:text/html;base64,downloads-page".to_owned(),
            "data:text/html;base64,history-page".to_owned(),
        ]);
        assert!(is_authorized_action_source(
            "data:text/html;base64,history-page",
            true,
            true,
            &pages,
        ));
        assert!(!is_authorized_action_source(
            "https://evil.example/",
            true,
            true,
            &pages,
        ));
        assert!(!is_authorized_action_source(
            "data:text/html;base64,history-page",
            false,
            true,
            &pages,
        ));
        assert!(!is_authorized_action_source(
            "data:text/html;base64,history-page",
            true,
            false,
            &pages,
        ));
    }

    #[test]
    fn library_action_routes_are_scoped_and_reject_malformed_values() {
        assert!(matches!(
            parse_library_action("https://session-browser.invalid/history/clear/week"),
            Some(LibraryAction::ClearHistory(HistoryClearScope::Week))
        ));
        assert_eq!(
            parse_library_action("https://session-browser.invalid/bookmarks/remove/bookmark_one"),
            Some(LibraryAction::RemoveBookmark("bookmark_one".into()))
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/history/remove/68747470733a2f2f6578616d706c652e636f6d"),
            Some(LibraryAction::RemoveHistory("https://example.com".into()))
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/downloads/remove/download_123"),
            Some(LibraryAction::RemoveDownload("download_123".into()))
        );
        assert_eq!(
            parse_library_action("https://session-browser.invalid/downloads/clear/finished"),
            Some(LibraryAction::ClearFinishedDownloads)
        );
        for invalid in [
            "https://session-browser.invalid/history/clear/yesterday",
            "https://session-browser.invalid/history/remove/xyz",
            "https://session-browser.invalid/bookmarks/remove/../state",
            "https://session-browser.invalid/history/clear/all/extra",
            "https://other.invalid/history/clear/all",
        ] {
            assert!(parse_library_action(invalid).is_none());
        }
    }

    #[test]
    fn download_action_routes_require_a_valid_kind_and_record_id() {
        assert_eq!(
            parse_download_action("https://session-browser.invalid/downloads/open/download_123"),
            Some(("download_123", false))
        );
        assert_eq!(
            parse_download_action("https://session-browser.invalid/downloads/reveal/download_123"),
            Some(("download_123", true))
        );
        for invalid in [
            "https://session-browser.invalid/downloads/delete/download_123",
            "https://session-browser.invalid/downloads/open/../secret",
            "https://session-browser.invalid/downloads/open/",
            "https://other.invalid/downloads/open/download_123",
            "https://session-browser.invalid/downloads/open/download_123?query=1",
        ] {
            assert_eq!(parse_download_action(invalid), None);
        }
    }
}


#[derive(Debug, Eq, PartialEq)]
enum LibraryAction {
    RemoveHistory(String),
    ClearHistory(HistoryClearScope),
    RemoveBookmark(String),
    RemoveDownload(String),
    ClearFinishedDownloads,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HistoryClearScope {
    Hour,
    Day,
    Week,
    Month,
    All,
}

fn is_authorized_action_source(
    frame_url: &str,
    is_main_frame: bool,
    user_gesture: bool,
    registered_pages: &HashSet<String>,
) -> bool {
    is_main_frame && user_gesture && registered_pages.contains(frame_url)
}

fn parse_library_action(url: &str) -> Option<LibraryAction> {
    let path = url.strip_prefix("https://session-browser.invalid/")?;
    let mut parts = path.split('/');
    let section = parts.next()?;
    let action = parts.next()?;
    let value = parts.next()?;
    if parts.next().is_some()
        || value.is_empty()
        || value.contains('?')
        || value.contains('#')
    {
        return None;
    }

    match (section, action) {
        ("history", "remove") => {
            let decoded = decode_hex(value)?;
            Some(LibraryAction::RemoveHistory(decoded))
        }
        ("history", "clear") => {
            let scope = match value {
                "hour" => HistoryClearScope::Hour,
                "day" => HistoryClearScope::Day,
                "week" => HistoryClearScope::Week,
                "month" => HistoryClearScope::Month,
                "all" => HistoryClearScope::All,
                _ => return None,
            };
            Some(LibraryAction::ClearHistory(scope))
        }
        ("bookmarks", "remove") => {
            if !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            {
                return None;
            }
            Some(LibraryAction::RemoveBookmark(value.to_owned()))
        }
        ("downloads", "remove") => {
            if !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            {
                return None;
            }
            Some(LibraryAction::RemoveDownload(value.to_owned()))
        }
        ("downloads", "clear") if value == "finished" => {
            Some(LibraryAction::ClearFinishedDownloads)
        }
        _ => None,
    }
}

fn decode_hex(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 8192 || !value.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(value.len() / 2);
    for pair in value.as_bytes().chunks_exact(2) {
        let high = (pair[0] as char).to_digit(16)? as u8;
        let low = (pair[1] as char).to_digit(16)? as u8;
        bytes.push((high << 4) | low);
    }
    String::from_utf8(bytes).ok()
}

fn apply_library_action(
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
    action: LibraryAction,
) -> Result<String, Box<dyn Error>> {
    let mut guard = session_context
        .lock()
        .map_err(|_| std::io::Error::other("browser session is unavailable"))?;
    let context = guard
        .as_mut()
        .ok_or_else(|| std::io::Error::other("browser session is unavailable"))?;

    match action {
        LibraryAction::RemoveHistory(url) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous history cannot be changed",
                ).into());
            }
            context.remove_history_entry(&url)?;
            Ok(resources::history_page_url(
                context.library().history.as_slice(),
                true,
            ))
        }
        LibraryAction::ClearHistory(scope) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous history cannot be changed",
                ).into());
            }
            match scope {
                HistoryClearScope::All => {
                    context.clear_history()?;
                }
                HistoryClearScope::Hour
                | HistoryClearScope::Day
                | HistoryClearScope::Week
                | HistoryClearScope::Month => {
                    let seconds = match scope {
                        HistoryClearScope::Hour => 60 * 60,
                        HistoryClearScope::Day => 24 * 60 * 60,
                        HistoryClearScope::Week => 7 * 24 * 60 * 60,
                        HistoryClearScope::Month => 30 * 24 * 60 * 60,
                        HistoryClearScope::All => 0,
                    };
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs()
                        .min(i64::MAX as u64) as i64;
                    context.clear_history_since(now.saturating_sub(seconds))?;
                }
            }
            Ok(resources::history_page_url(
                context.library().history.as_slice(),
                true,
            ))
        }
        LibraryAction::RemoveBookmark(id) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile bookmarks",
                ).into());
            }
            context.remove_bookmark(&id)?;
            Ok(resources::bookmarks_page_url(
                context.library().bookmarks.as_slice(),
                true,
            ))
        }
        LibraryAction::RemoveDownload(id) => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile downloads",
                ).into());
            }
            context.remove_download_record(&id)?;
            Ok(resources::downloads_page_url(
                context.library().downloads.as_slice(),
                true,
            ))
        }
        LibraryAction::ClearFinishedDownloads => {
            if context.is_anonymous_tab(tab_id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "anonymous tabs cannot modify regular-profile downloads",
                ).into());
            }
            context.clear_finished_downloads()?;
            Ok(resources::downloads_page_url(
                context.library().downloads.as_slice(),
                true,
            ))
        }
    }
}
