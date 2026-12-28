use std::env;

fn main() {
    let version = env::var("SESSION_BROWSER_BUILD_VERSION")
        .or_else(|_| env::var("CARGO_PKG_VERSION"))
        .unwrap_or_else(|_| "0.1.0-alpha.0".to_owned());

    println!("cargo:rustc-env=SESSION_BROWSER_BUILD_VERSION={version}");
    println!("cargo:rerun-if-env-changed=SESSION_BROWSER_BUILD_VERSION");
}
