//! Application composition root for the native Rust browser.
use cef::*;

#[cfg(target_os = "windows")]
use crate::shared::storage::{application_data_dir, ApplicationStateStore};

#[cfg(target_os = "windows")]
fn should_check_updates_on_start() -> bool {
    let result = (|| {
        let path = application_data_dir()?.join("state.json");
        let mut store = ApplicationStateStore::new(path);
        let state = store.load_or_create_default()?;
        Ok::<bool, Box<dyn std::error::Error>>(state.settings.check_updates_on_start)
    })();

    // A missing state file gets the documented default. If state is corrupt or
    // inaccessible, do not block startup on a network request.
    result.unwrap_or(false)
}

pub mod application;
pub mod engine;
pub mod features;
pub mod sessions;
pub mod storage;
pub mod data;
pub mod ui;

#[cfg(target_os = "macos")]
pub type Library = library_loader::LibraryLoader;
#[cfg(not(target_os = "macos"))]
pub struct Library;

#[allow(dead_code)]
pub fn load_cef() -> Library {
    #[cfg(target_os = "macos")]
    let library = {
        let loader = library_loader::LibraryLoader::new(&std::env::current_exe().unwrap(), false);
        assert!(loader.load());
        loader
    };
    #[cfg(not(target_os = "macos"))]
    let library = Library;

    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    #[cfg(target_os = "macos")]
    crate::mac::setup_session_application();

    library
}

#[allow(dead_code)]
pub fn run_main(main_args: &MainArgs, cmd_line: &CommandLine, sandbox_info: *mut u8) {
    let switch = CefString::from("type");
    let is_browser_process = cmd_line.has_switch(Some(&switch)) != 1;
    let ret = execute_process(Some(main_args), None, sandbox_info);

    if is_browser_process {
        #[cfg(target_os = "windows")]
        if should_check_updates_on_start() {
            features::updates::check_for_updates();
        }
        assert_eq!(ret, -1, "cannot execute browser process");
    } else {
        let process_type = CefString::from(&cmd_line.switch_value(Some(&switch)));
        assert!(
            ret >= 0,
            "cannot execute non-browser process: {process_type}"
        );
        return;
    }

    let mut app = application::SessionApp::new();
    let settings = Settings {
        no_sandbox: !cfg!(feature = "sandbox") as _,
        ..Default::default()
    };
    assert_eq!(
        initialize(
            Some(main_args),
            Some(&settings),
            Some(&mut app),
            sandbox_info
        ),
        1
    );

    #[cfg(target_os = "macos")]
    let _delegate = crate::mac::setup_session_app_delegate();

    run_message_loop();
    shutdown();
}
