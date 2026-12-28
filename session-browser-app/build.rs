use std::env;

fn main() {
    let version = env::var("SESSION_BROWSER_BUILD_VERSION")
        .or_else(|_| env::var("CARGO_PKG_VERSION"))
        .unwrap_or_else(|_| "0.1.0-alpha.0".to_owned());

    println!("cargo:rustc-env=SESSION_BROWSER_BUILD_VERSION={version}");
    println!("cargo:rerun-if-env-changed=SESSION_BROWSER_BUILD_VERSION");
    println!("cargo:rerun-if-changed=resources/session_browser_r.ico");

    #[cfg(target_os = "windows")]
    {
        // CEF reads these resource IDs for large/small window icons.
        winres::WindowsResource::new()
            .set_icon_with_id("resources/session_browser_r.ico", "120")
            .set_icon_with_id("resources/session_browser_r.ico", "121")
            .set("ProductName", "{session::browser} [R]")
            .set("FileDescription", "{session::browser} [R]")
            .compile()
            .expect("failed to embed Session Browser Rust edition icons");
    }
}
