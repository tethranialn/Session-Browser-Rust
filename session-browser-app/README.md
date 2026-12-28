# {session::browser} [R] — application prototype

Windows-first CEF application prototype based on the upstream `CEF reference sample` flow from [tauri-apps/cef-rs](https://github.com/tauri-apps/cef-rs).

The app is split into domain layers (`application`, `engine/cef`, `sessions`, `features`, and `ui`). The current milestone includes:
- a native Windows process hosting Chromium through CEF;
- a bundled, offline-capable start page with web search and quick links to major AI services;
- a `--url=...` command-line override for opening a specific page;
- native Windows titles ending with `{session::browser} [R]`, plus a separate Rust-edition application icon;
- an in-memory group/tab workspace implementing {session::browser} [R] profile identity rules;
- CEF request contexts mapped to dedicated Rust profile directories, separate from Electron data;
- a CEF navigation callback enforcing HTTP(S)-only URLs, rejecting URL credentials, and applying per-group domain policy;
- GitHub update checks that require both the Windows setup EXE and its SHA-256 checksum.

The engine-independent core now also covers settings, recovery-safe persistence, account metadata, bookmarks, history, downloads, permission rules, cookie bundles, encrypted backups, sidebar/player state, extension manifest validation and tab layout/shortcuts. The CEF integration has been added to the app but still needs a successful Windows build and runtime smoke test before it is considered verified.

This is still a browser shell, not a feature-complete port of the Electron release. Visible tab controls, an address bar, full group management, session restoration, permissions, downloads and the rest of the {session::browser} [R] UI are subsequent milestones.

Build on Windows after exporting the matching CEF binaries and setting `CEF_PATH`. Generate the multi-resolution app icon first (ImageMagick is required):

```powershell
Set-Location session-browser-app
magick resources/session_browser_r.svg -background none -define "icon:auto-resize=256,128,64,48,32,16" resources/session_browser_r.ico
cargo generate-lockfile
cargo build --release --locked --lib
```
