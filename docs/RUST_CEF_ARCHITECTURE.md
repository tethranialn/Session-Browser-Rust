# {session::browser} [R]: architecture audit for the Rust + CEF port

## Scope and baseline

This audit is based on the existing Electron implementation on `main` at commit
`757f9c67e27c84e3af822b228864f194f0ed4c33` (application version `0.42.2`).
It describes observed behavior, not an assumption that Electron APIs have direct CEF equivalents.

The Rust implementation is visibly branded as `{session::browser} [R]` and now lives in the separate `Session-Browser-Rust`
repository. The original Electron application in `tethranialn/Browser` remains
the reference implementation and is not modified by Rust development.

## Existing application boundaries

| Area | Current location | Observed responsibility |
|---|---|---|
| Application and browser lifecycle | `session-browser/src/main.js` | Electron app/window lifecycle, Chromium views, navigation, session creation, permissions, downloads, backup/restore, updates, and IPC handlers. |
| UI rendering | `session-browser/src/renderer.js` | Groups, tabs, dialogs, start page, settings, widgets, layout, and browser chrome. |
| UI bridge | `session-browser/src/preload.js` | Explicit `browserAPI` methods backed by `ipcRenderer.invoke/send`. |
| Per-page preload | `session-browser/src/content-preload.js` | Page-side events and narrowly scoped browser integration. |
| Persistent state | `session-browser/src/persistence.js` plus state code in `main.js` | Durable writes, backups, JSON validation/recovery, and paired state/account transactions. |
| Session profile import | `session-browser/src/partition-transaction.js` | Journalled replacement and rollback of Chromium profile directories. |
| Security policy | `session-browser/src/security.js` plus `main.js` | HTTP(S)-only URL parsing, permission rule normalization, navigation guards, trusted IPC sender checks, and deny-by-default site permissions. |
| Browser data and AI | `library.js`, `backup-*.js`, `ai-*.js`, `sidebar.js`, and related modules | Supporting features; these should be ported after the browser/session foundation. |

The main process currently contains roughly 4,000 lines and the renderer roughly
2,400 lines. Do not attempt a mechanical line-by-line translation. Extract domain
rules first, then introduce explicit Rust services and adapters.

## Session and profile semantics (critical compatibility contract)

The current profile identity is not based on the account email or account ID.
It is derived from the group and tab:

1. **Isolated group, regular tab:** each tab receives its own persistent Chromium
   partition named `psb_<tab-id>`. Two tabs in the same isolated group do not
   share cookies or local storage.
2. **Normal-browser group, regular tab:** all tabs in that group share one
   persistent partition named `psb_<group-id>`.
3. **Anonymous tab:** receives its own non-persistent partition named
   `psb_anon_<tab-id>`, independently of group type.
4. **Accounts:** account IDs are metadata used for account selection and credential
   insertion. They do not determine the Chromium profile partition.
5. **Permissions:** persistent permission rules are keyed by normal-browser group
   or isolated tab. Rules for anonymous sessions are not persisted.
6. **Startup:** persisted tabs are restored dormant; the active tab is cleared on
   startup and a user action activates a tab.
7. **Persistence:** anonymous tabs are excluded from the saved group tab lists.
   Do not persist anonymous URLs or session identity as regular saved tabs.

These rules need explicit unit tests before any engine integration. A regression in
this area can silently merge accounts or discard authentication state.

## Navigation and security invariants

- Browser navigation accepts HTTP and HTTPS URLs only; embedded username/password
  components in URLs are rejected.
- Isolated groups are restricted to their configured host and subdomains.
- Normal-browser groups can navigate across ordinary HTTP(S) sites.
- Site permissions are denied until the user configures a rule.
- The Electron main window uses context isolation, a sandboxed preload, disabled
  Node integration, and web security.
- Browser page navigation and window-opening handlers reject unsupported schemes.
- Renderer requests are checked against the trusted application web contents.

A Rust/CEF port must recreate these as engine-independent policy code and test
them separately from UI behavior. CEF callback wiring must not become the only
place where the security policy lives.

## Persistence, backups, and recovery

The existing implementation has more protection than a simple JSON save:

- state and accounts are validated before use;
- atomic file replacement and backup copies are used;
- paired state/account changes use a journalled transaction;
- profile imports stage the new profile tree before replacing existing profiles;
- import recovery either finalizes a committed state or rolls the profile directories
  back after an interrupted operation;
- archive paths and profile-relative paths are validated.

The new application must not write into the existing Electron profile directories
or rewrite the Electron data format in place during the prototype. Define a new
versioned Rust data format and an explicit, separately tested migration/import
path. Preserve original profile backups until the new engine has been verified.

## Test baseline

The current Electron tests are in `session-browser/test/`:

- `smoke.js` launches the actual Electron application and walks through core UI
  screens and group creation.
- `data.js` checks that tabs/groups survive restart, that tabs in an isolated
  group do not share local storage, and that sign-in state survives restart.

The existing `CI` workflow installs Node 24 and runs `xvfb-run -a npm run smoke`
inside `session-browser/`. These tests must continue to pass unchanged while the
Rust implementation is developed in parallel.

The Rust core has its own CI workflow. Its tests cover profile identity,
workspace lifecycle and engine-independent navigation policy without requiring
a Chromium runtime. The Windows CEF adapter now parses top-level URLs with CEF's
URL parser and calls the policy from `RequestHandler::on_before_browse`. It
allows the exact bundled start page and validates other top-level navigations
against the tab's group policy. This adapter code still needs a successful
Windows build and runtime smoke test.

## Rust implementation layout and parity status

The Rust implementation applies the same responsibility-based separation to the Electron reference:

```text
rust-core/src/
  core/       settings, security, persistence, versioned state
  sessions/   partition identities, cookies, site permissions
  tabs/       groups, tabs, snapshots, layout, shortcuts, context menus
  data/       accounts, bookmarks, history, downloads, backup formats
  features/   AI catalogue, sidebar/player state, extension manifest
session-browser-app/src/shared/
  application.rs
  engine/cef/
  sessions/
  storage/
  data/
  features/
  ui/
```

Current Rust coverage includes profile identity, default-deny permission records, cookie bundle validation, URL policy, workspace lifecycle/restore, layout and context menu models, settings normalization, account metadata, bookmark/history/download stores, backup package validation, encrypted state/account backup and atomic state recovery. The app session context now exposes durable bookmark add/edit/remove/reorder operations, merged bookmark/history suggestions, single-entry and time-range history deletion, and finished-download metadata cleanup without deleting files. The app adapter persists selected-tab navigation and history from CEF main-frame address-change events (including same-document navigation) and updates history titles separately from visit timestamps. It restores the last regular tab.

The CEF Views BrowserView native toolbar is configured as the initial navigation toolbar. The typed tab strip is currently a presentation model: the UI does not yet create/switch/close multiple BrowserViews. Permission decisions, downloads, bookmarks and sidebar/player models also still need their complete native CEF event and UI wiring. Chromium profile-directory backup/restore and an OS-backed secret vault are not implemented. Do not describe those features as complete until their adapters and tests exist.

Development continues on `main`. Core and Windows app CI cover unit tests and an installer startup smoke test. Windows prereleases are only published through an explicit manual workflow dispatch.

## Browser runtime choice and security gate

A Tauri 3 CEF runtime was evaluated as a possible way to reduce the amount of
native window and packaging code. It exposes per-webview CEF request contexts and
has integrated bundling, so it remains a useful comparison point. However, the
official Tauri CEF documentation still labels this as a Tauri 3.0 alpha API and
states that its Windows runtime currently runs unsandboxed regardless of the
sandbox policy; `Required` therefore refuses to start on Windows. That is not
an acceptable default for a browser product that hosts arbitrary websites.
Do not select that runtime for the Windows product unless this limitation is
resolved and verified in a real build, or the owner explicitly approves the
security trade-off.

References checked on 2026-12-29:
- [Tauri 3 CEF runtime status, packaging and Windows sandbox limitation](https://v3.tauri.app/develop/cef/)
- [cef-rs supported platforms, CEF download and bundling helpers](https://github.com/tauri-apps/cef-rs)
- [The published Rust CEF crate](https://docs.rs/cef/latest/cef/)

The current proof-of-concept direction therefore remains the direct Rust
`cef` binding from `tauri-apps/cef-rs`, with the upstream Windows sandbox and
bootstrap packaging path tested explicitly. Do not set `no_sandbox` merely to
make the first window launch. If the sandboxed build is not working, stop and
record the blocker rather than silently shipping an unsandboxed browser.

## Rust port boundaries

Recommended initial modules:

- `domain`: group kind, tab identity, profile identity, validation, and persistence
  policy. No Electron or CEF types.
- `storage`: versioned application state, atomic writes, backup/recovery, and
  migration tooling. Do not implement profile directory copying until its crash
  semantics have tests.
- `engine`: a narrow browser-engine interface for creating contexts, browser views,
  navigation, events, permissions, downloads, and shutdown.
- `cef`: the concrete CEF adapter, isolated behind the engine interface.
- `application`: coordinates windows, tabs, groups, accounts, settings, and engine
  instances.
- `ui`: initially HTML/CSS can preserve the current interaction model; it must
  communicate through a typed, validated command/event boundary rather than direct
  access to browser internals.

CEF is a native framework, not simply a Rust dependency. The Rust binding
project is [tauri-apps/cef-rs](https://github.com/tauri-apps/cef-rs), while the
published Cargo crate is named `cef`. The latest docs checked on 2026-12-29
show `158.1.1+158.0.7` as a candidate binding/CEF pair; treat that as a research
snapshot, not a production pin. Pin a specific pair only after the Windows proof
of concept builds and passes runtime checks. Validate its compatibility with the
chosen CEF distribution, subprocess model, message-loop integration, window
embedding, request-context lifecycle, sandbox, GPU, downloads, callbacks, and
redistribution requirements. The binding project provides CEF export/bundling
helpers, but their output must be verified for this application's layout.

The CEF proof of concept stores its test profile data under the Rust application's
own `Session Browser/Rust/Profiles` directory and never reuses or modifies the
Electron profile directory. Do not sign real accounts into the prototype until
the Windows installer and profile-isolation smoke tests pass.

## Implementation sequence and gates

### Gate 0 — domain characterization

- Codify the profile identity and anonymous-session rules in Rust unit tests.
- Codify HTTP(S)-only navigation, URL credential rejection, and isolated-group domain boundaries.
- Record the feature-to-module map and security/persistence invariants.
- Keep Electron files and its release workflow unchanged.

### Gate 1 — CEF proof of concept

- Build a minimal Windows app with one window and one CEF browser view.
- Verify navigation, subprocess startup/shutdown, message-loop integration, and
  repeatable packaging.
- Do not add persistent user profiles yet.

### Gate 2 — profile contexts

- Prove two regular tabs in one isolated group use distinct persistent contexts.
- Prove tabs in a normal-browser group share one context.
- Prove anonymous contexts are isolated, ephemeral, and removed on shutdown.
- Re-run the tests after an app restart.

### Gate 3 — application shell and parity

- Add typed commands/events and tab/group lifecycle.
- Port permissions, downloads, settings, and browser controls.
- Preserve the existing UI behavior where practical.
- Add a feature-by-feature parity checklist against the Electron app.

### Gate 4 — backup, account security, and AI

- Implement explicit data-format versioning and safe import/export.
- Integrate OS-backed secret storage; never replace it with plaintext storage.
- Port the AI Assistant only after the browser/session core is stable.

### Gate 5 — platform and release readiness

- Validate Windows, Linux, and macOS independently.
- Test upgrade/rollback, profile backup/restore, crash recovery, and CEF upgrades.
- Measure package size, startup time, memory, and stability instead of assuming
  improvements over Electron.

## Guardrails

- Never commit Rust migration work to the original Electron repository's `main`.
- Keep the original Electron `.github/workflows/release.yml` unchanged.
- Do not bump the Electron app version or create a release for the Rust prototype.
- Do not claim Windows/macOS behavior is tested until it has actually been run there.
- Keep each migration step small, testable, and reversible.
