# Session Browser: Electron → Rust + Chromium (CEF) Migration Plan

## Goal

Build a native Session Browser implementation with a Rust application core and an embedded Chromium engine, while keeping the existing Electron application working and unchanged during the migration.

The migration is exploratory and incremental. The current Electron application remains the reference implementation until the new implementation reaches feature and stability parity.

## Non-goals for the first milestone

- Do not replace or remove the Electron application.
- Do not change the existing release workflow (`.github/workflows/release.yml`).
- Do not change the production `main` branch as part of the migration work.
- Do not assume that a Rust/CEF implementation will automatically be smaller or simpler to package than Electron.
- Do not port every existing feature before validating the browser-engine integration.

## Proposed architecture

- **Rust application core:** application lifecycle, windows, tabs, navigation commands, session/profile management, settings, persistence, downloads coordination, and integration with operating-system services.
- **CEF (Chromium Embedded Framework):** embedded Chromium runtime and browser views.
- **UI layer:** initially HTML/CSS/JavaScript hosted by the application, or a native Rust UI if a prototype demonstrates a clear advantage. Reuse existing interaction patterns where practical, without coupling the core to the UI technology.
- **Persistence:** SQLite for application metadata and configuration where appropriate; Chromium profile directories remain the source of truth for browser cookies and web storage.
- **AI Assistant:** a separate Rust-facing service/module that integrates with configured APIs. Keep provider credentials and API configuration out of browser profile data where possible.

Conceptual flow:

```text
UI (HTML/CSS or native Rust UI)
            |
       Rust Core
            |
     CEF integration
            |
      Chromium engine
            |
  Independent profile storage
```

## Important technical validation

CEF is a native framework, not simply a Rust crate. The Rust binding project is
[tauri-apps/cef-rs](https://github.com/tauri-apps/cef-rs); its published crate is
named `cef` (not `cef-rs`). The latest docs checked for this migration on
2026-12-29 show `158.1.1+158.0.7` as a candidate binding/CEF pair. This is a
research snapshot, not yet the version pinned for the product: select and pin a
pair only after the Windows proof of concept builds and passes runtime checks.
The project also provides CEF export/bundling helpers; verify their output for
our exact application layout rather than assuming a generic bundle is complete.
Before committing to the integration, verify:

- CEF binary distribution, resources, locales, and helper/subprocess requirements on each target OS.
- CEF message-loop integration and safe communication between CEF callbacks and Rust application state.
- Window embedding and browser-view lifecycle management.
- Multiple browser instances/views and independent request contexts.
- Profile persistence: cookies, local storage, cache, permissions, and session restoration.
- Downloads, file dialogs, navigation events, permissions, certificates, and popup handling.
- GPU acceleration, sandbox configuration, crash handling, and process shutdown.
- Chromium/CEF upgrades and migration of user data between versions.
- Licensing and redistribution obligations for CEF and bundled Chromium components.

Do not treat any of these as solved until a working prototype demonstrates them.

## Milestones

### M0 — Repository and requirements audit

- Map the current Electron application structure and identify the browser, session, tab, settings, download, and AI Assistant responsibilities.
- Record existing user-visible behavior and platform-specific assumptions.
- Identify data formats and locations that may need migration or compatibility handling.
- Produce a feature inventory and a test checklist.
- Keep the audit and all new implementation work isolated from `main`.

**Exit criteria:** a reviewed feature map and a prioritized migration backlog based on the actual current code.

### M1 — Windows CEF proof of concept

Build a minimal Rust application that can:

- Start and shut down CEF reliably.
- Create an application window with an embedded Chromium view.
- Navigate to a URL and display page content.
- Provide basic back, forward, reload, and address-bar actions.
- Handle CEF subprocesses and resources correctly.
- Build and run from a documented local development setup.

**Exit criteria:** repeatable Windows build and smoke test, with no changes to the existing Electron app.

### M2 — Tabs and independent profiles

- Add tab creation, selection, closing, and browser-view lifecycle handling.
- Create and select independent persistent browser profiles.
- Verify that cookies and web storage do not leak between profiles.
- Restore profiles and sessions after application restart.
- Test multiple simultaneously active profiles and browser views.

**Exit criteria:** automated or reproducible tests demonstrate isolation and persistence across restarts.

### M3 — Session Browser feature parity

Port functionality based on the M0 inventory, prioritizing:

1. Account/session switching.
2. Tab and window workflows.
3. Profile management and persistence.
4. Downloads and relevant browser settings.
5. Existing application preferences and quality-of-life features.

Avoid implementing features that are not present in the existing product without an explicit product decision.

**Exit criteria:** agreed feature checklist passes against the new implementation.

### M4 — AI Assistant and API integration

- Port the AI Assistant only after the browser core and profile model are stable.
- Preserve supported API configuration and provider behavior based on the existing implementation.
- Handle secrets securely and avoid logging credentials.
- Add clear error handling for network, authentication, rate-limit, and provider failures.

**Exit criteria:** documented tests for configured providers and failure cases.

### M5 — Cross-platform packaging and release readiness

- Validate Windows, Linux, and macOS CEF distributions and platform-specific integration.
- Package all required CEF binaries, resources, locales, and subprocess executables.
- Add signing/notarization where applicable.
- Establish a tested Chromium/CEF upgrade process.
- Add CI builds and smoke tests for supported platforms.
- Document installation, upgrades, rollback, and user-data backup.

**Exit criteria:** repeatable release candidates on every platform that the project officially chooses to support.

## Risk-reduction strategy

1. Start with Windows, but keep platform-specific code behind small interfaces.
2. Keep the Electron implementation available as a fallback throughout development.
3. Do not migrate or overwrite user profile data during early prototypes.
4. Test profile isolation before building the rest of the product around the profile model.
5. Pin a known CEF version for each prototype and document the matching Rust binding version.
6. Measure startup time, memory use, package size, and stability instead of assuming improvements.
7. Upgrade CEF deliberately and test user-data compatibility before shipping updates.

## Initial implementation order

1. Audit the existing `session-browser/` application and document its actual behavior.
2. Create a minimal Rust workspace and a Windows CEF proof of concept.
3. Prove one browser view, then multiple views, then isolated persistent profiles.
4. Only after those tests pass, begin porting product features.

## Definition of done for the migration

The migration is complete only when the new implementation has passed the agreed feature checklist, profile-isolation and persistence tests, platform packaging checks, upgrade/rollback tests, and release smoke tests. Until then, the Electron application remains the supported reference implementation.
