//! GitHub-based self-update check for the Windows installer.
use reqwest::blocking::Client;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{env, fs::File, io::Write, path::PathBuf, process::Command, time::Duration};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONINFORMATION, MB_YESNO, MessageBoxW,
};

const RELEASES_API: &str =
    "https://api.github.com/repos/tethranialn/Session-Browser-Rust/releases?per_page=100";
const INSTALLER_ASSET: &str = "Session-Browser-Rust-setup.exe";
const CHECKSUM_ASSET: &str = "Session-Browser-Rust-setup.exe.sha256";

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    name: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

struct AvailableUpdate {
    version: Version,
    name: String,
    prerelease: bool,
    installer_url: String,
    checksum_url: String,
}

fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn client() -> Result<Client, reqwest::Error> {
    Client::builder()
        .user_agent(concat!(
            "SessionBrowser-R/",
            env!("SESSION_BROWSER_BUILD_VERSION")
        ))
        .timeout(Duration::from_secs(8))
        .build()
}

fn find_update(client: &Client) -> Result<Option<AvailableUpdate>, Box<dyn std::error::Error>> {
    let current = Version::parse(env!("SESSION_BROWSER_BUILD_VERSION"))?;
    let releases: Vec<GitHubRelease> = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()?
        .error_for_status()?
        .json()?;

    let latest = releases
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let version_text = release.tag_name.strip_prefix('v')?;
            let version = Version::parse(version_text).ok()?;
            if version <= current {
                return None;
            }

            let installer = release
                .assets
                .iter()
                .find(|asset| asset.name == INSTALLER_ASSET)?;
            let checksum = release
                .assets
                .iter()
                .find(|asset| asset.name == CHECKSUM_ASSET)?;

            Some(AvailableUpdate {
                version,
                name: release.name.unwrap_or_else(|| release.tag_name),
                prerelease: release.prerelease,
                installer_url: installer.browser_download_url.clone(),
                checksum_url: checksum.browser_download_url.clone(),
            })
        })
        .max_by(|left, right| left.version.cmp(&right.version));

    Ok(latest)
}

fn ask_to_install(update: &AvailableUpdate) -> bool {
    let release_kind = if update.prerelease {
        "предварительная сборка"
    } else {
        "стабильная версия"
    };
    let message = format!(
        "Доступно обновление {{session::browser}} [R]: {} ({release_kind}).\n\nУстановить его сейчас?",
        update.name
    );
    let message = wide_null(&message);
    let title = wide_null("Обновление {session::browser} [R]");

    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONINFORMATION,
        ) == IDYES
    }
}

fn download(client: &Client, url: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let bytes = client
        .get(url)
        .header("Accept", "application/octet-stream")
        .send()?
        .error_for_status()?
        .bytes()?;
    Ok(bytes.to_vec())
}

fn verify_checksum(
    installer: &[u8],
    checksum_text: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let checksum_text = std::str::from_utf8(checksum_text)?;
    let expected = checksum_text
        .split_whitespace()
        .next()
        .ok_or("installer checksum file is empty")?
        .to_ascii_lowercase();
    let actual = format!("{:x}", Sha256::digest(installer));

    if expected != actual {
        return Err("downloaded installer SHA-256 does not match release checksum".into());
    }
    Ok(())
}

fn install_update(
    client: &Client,
    update: &AvailableUpdate,
) -> Result<(), Box<dyn std::error::Error>> {
    let installer = download(client, &update.installer_url)?;
    let checksum = download(client, &update.checksum_url)?;
    verify_checksum(&installer, &checksum)?;

    let installer_path: PathBuf =
        env::temp_dir().join(format!("Session-Browser-Rust-setup-{}.exe", update.version));
    let mut file = File::create(&installer_path)?;
    file.write_all(&installer)?;
    file.sync_all()?;

    Command::new(&installer_path)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .spawn()?;

    // The installer can now replace the files after this browser process exits.
    std::process::exit(0);
}

pub fn check_for_updates() {
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let client = client()?;
        if let Some(update) = find_update(&client)? {
            if ask_to_install(&update) {
                install_update(&client, &update)?;
            }
        }
        Ok(())
    })();

    if let Err(error) = result {
        // Updates must never prevent the browser from starting.
        eprintln!("{{session::browser}} [R] update check failed: {error}");
    }
}
