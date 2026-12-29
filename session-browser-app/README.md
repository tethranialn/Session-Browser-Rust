# {session::browser} [R] — application

Windows-first Rust/CEF browser application. The original Electron implementation remains the behavioural reference; no Electron production files or release workflow are modified by this branch.

## Module layout

```text
src/shared/
  application.rs            process/window composition and startup
  engine/cef/               CEF client, navigation, display, lifecycle, tasks
    platform/               native title/window integration per OS
  sessions/                 workspace/profile to CEF RequestContext adapter
  storage/                  validated state files and encrypted backup service
  data/                     app-facing exports of data domain models
  features/                 updater and feature adapters
  ui/                       branding and typed UI presentation models
```

The native CEF bootstrap and platform entry points live outside `shared/`. Domain rules remain in `rust-core`, so most validation and persistence logic is unit-testable without starting Chromium.

## Implemented app behavior

- Restores the saved first regular tab and its last known HTTP(S) URL. Anonymous tabs are not restored.
- Writes workspace, settings, permission, account and library metadata to a Rust-only data directory with atomic replacement and validated fallback recovery.
- Persists top-level navigation URLs and page titles to the owning tab and records safe HTTP(S) visits in history.
- Creates persistent CEF request contexts per profile identity; anonymous contexts use no disk cache.
- Uses CEF Views by default and enables the BrowserView's native toolbar in Chrome runtime style. `--use-native` selects the native platform host path.
- Applies per-tab navigation policy and the `{session::browser} [R]` product title.
- Provides tested models for tab/group presentation, address input, context menus, confirmation dialogs, start-page services and side-panel state.
- Exports and restores validated workspace/settings/permissions/library state in a password-encrypted AES-GCM backup. Account metadata is optional; encrypted account payloads require a separate explicit opt-in.

Backups do not yet include Chromium profile folders. The app does not yet expose a complete multi-BrowserView tab strip, permission prompt UI, CEF download manager, profile import/restore transaction, or the full Electron feature set.

## Build on Windows

Export the matching CEF binaries and set `CEF_PATH`. Generate the multi-resolution product icon (ImageMagick is required), then:

```powershell
Set-Location session-browser-app
magick resources/session_browser_r.svg -background none -define "icon:auto-resize=256,128,64,48,32,16" resources/session_browser_r.ico
cargo generate-lockfile
cargo fmt --all -- --check
cargo test --locked --lib
cargo build --release --locked --lib
```

A successful compile is not a runtime smoke test. The complete installer test is performed by the Windows Actions pipeline.
