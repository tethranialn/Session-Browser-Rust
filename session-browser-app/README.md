# Session Browser application prototype

Windows-first CEF application prototype based on the upstream `cefsimple` flow from [tauri-apps/cef-rs](https://github.com/tauri-apps/cef-rs).

The current milestone includes:
- a native Windows process hosting Chromium through CEF;
- a bundled, offline-capable start page with web search and quick links to major AI services;
- a `--url=...` command-line override for opening a specific page;
- native Windows title updates and window activation;
- GitHub update checks that require both the Windows setup EXE and its SHA-256 checksum.

This is still a browser shell, not a feature-complete port of the Electron release. Browser tabs, a native address bar, profile/session isolation, permissions, downloads and the rest of the Session Browser UI are subsequent milestones.

Build on Windows after exporting the matching CEF binaries and setting `CEF_PATH`:

```powershell
cargo generate-lockfile
cargo build --release --locked --lib
```
