# Session Browser application prototype

Windows-only CEF application prototype based on the upstream `cefsimple` flow from [tauri-apps/cef-rs](https://github.com/tauri-apps/cef-rs).

The first milestone is intentionally narrow: launch a native Windows window hosting CEF/Chromium. It is not yet a complete port of the Electron interface (tabs, address bar, profile management and the rest still need to be implemented).

The app checks GitHub Releases for newer SemVer-tagged versions containing both the Windows setup EXE and its SHA-256 checksum. Updates are offered at startup and a failed/offline update check never prevents the browser from opening.

Build on Windows after exporting the matching CEF binaries and setting `CEF_PATH`:

```powershell
cargo generate-lockfile
cargo build --release --lib
```
