//! CEF request-context lifecycle backed by durable Session Browser workspace state.

use cef::*;
use session_browser_core::{
    GroupKind,
    accounts::{Account, AccountStore},
    data::{Bookmark, DownloadRecord, LibraryError, LibrarySuggestion},
    core::{settings::BrowserSettings, state::{APPLICATION_STATE_VERSION, PersistedApplicationState}},
    library::BrowserLibrary,
    navigation::GroupNavigationPolicy,
    permissions::{PermissionDecision, PermissionDefault, PermissionName, PermissionStore, canonical_origin},
    workspace::{BrowserWorkspace, WorkspaceError},
};
use std::{
    collections::HashMap,
    error::Error,
    io,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::shared::storage::{
    application_data_dir, ApplicationStateStore, PasswordVaultStore,
};

#[derive(Clone, Debug)]
struct ClosedTabRecord {
    group_id: String,
    tab_id: String,
    url: Option<String>,
    title: String,
}

pub struct SessionContext {
    workspace: BrowserWorkspace,
    recently_closed_tabs: Vec<ClosedTabRecord>,
    profiles_root: PathBuf,
    contexts: HashMap<String, RequestContext>,
    state_store: ApplicationStateStore,
    password_vault: PasswordVaultStore,
    persisted_state: PersistedApplicationState,
}


pub const SITE_PERMISSION_NAMES: &[PermissionName] = &[
    PermissionName::MediaAudio,
    PermissionName::MediaVideo,
    PermissionName::Geolocation,
    PermissionName::Notifications,
    PermissionName::ClipboardRead,
    PermissionName::ClipboardSanitizedWrite,
    PermissionName::Midi,
    PermissionName::MidiSysex,
    PermissionName::PointerLock,
    PermissionName::Serial,
    PermissionName::Usb,
    PermissionName::Hid,
    PermissionName::LocalFonts,
    PermissionName::IdleDetection,
    PermissionName::LocalNetwork,
    PermissionName::LoopbackNetwork,
];

fn cef_content_setting_type(permission: PermissionName) -> Option<ContentSettingTypes> {
    Some(match permission {
        PermissionName::MediaAudio => ContentSettingTypes::MEDIASTREAM_MIC,
        PermissionName::MediaVideo => ContentSettingTypes::MEDIASTREAM_CAMERA,
        PermissionName::Geolocation => ContentSettingTypes::GEOLOCATION,
        PermissionName::Notifications => ContentSettingTypes::NOTIFICATIONS,
        PermissionName::ClipboardRead => ContentSettingTypes::CLIPBOARD_READ_WRITE,
        PermissionName::ClipboardSanitizedWrite => ContentSettingTypes::CLIPBOARD_SANITIZED_WRITE,
        PermissionName::Midi => ContentSettingTypes::MIDI,
        PermissionName::MidiSysex => ContentSettingTypes::MIDI_SYSEX,
        PermissionName::PointerLock => ContentSettingTypes::POINTER_LOCK,
        PermissionName::Serial => ContentSettingTypes::SERIAL_GUARD,
        PermissionName::Usb => ContentSettingTypes::USB_GUARD,
        PermissionName::Hid => ContentSettingTypes::HID_GUARD,
        PermissionName::LocalFonts => ContentSettingTypes::LOCAL_FONTS,
        PermissionName::IdleDetection => ContentSettingTypes::IDLE_DETECTION,
        PermissionName::LocalNetwork => ContentSettingTypes::LOCAL_NETWORK,
        PermissionName::LoopbackNetwork => ContentSettingTypes::LOOPBACK_NETWORK,
        PermissionName::DisplayCapture
        | PermissionName::GeolocationApproximate
        | PermissionName::Fullscreen
        | PermissionName::OpenExternal => return None,
    })
}

fn library_error(error: LibraryError) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid browser library operation: {error:?}"),
    )
}

static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(0);
static NEXT_GROUP_ID: AtomicU64 = AtomicU64::new(0);

fn next_tab_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed);
    format!("tab_{timestamp:x}_{sequence:x}")
}

fn next_isolated_group_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_GROUP_ID.fetch_add(1, Ordering::Relaxed);
    format!("group_isolated_{timestamp:x}_{sequence:x}")
}

impl SessionContext {
    /// Load the saved workspace, or create a fresh default profile on first launch.
    ///
    /// Corrupt primary and backup state is reported instead of being replaced with
    /// an empty workspace, so a failed read cannot silently orphan user profiles.
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let app_data = application_data_dir()?;
        std::fs::create_dir_all(&app_data)?;
        let profiles_root = app_data.join("Profiles");
        std::fs::create_dir_all(&profiles_root)?;

        let mut state_store = ApplicationStateStore::new(app_data.join("state.json"));
        let mut persisted_state = state_store.load_or_create_default()?;
        let interrupted_downloads = persisted_state
            .library
            .downloads
            .mark_interrupted_as_failed();
        if interrupted_downloads > 0 {
            eprintln!(
                "Marked {interrupted_downloads} interrupted download(s) as failed after restart"
            );
        }
        let mut workspace = BrowserWorkspace::restore_snapshot(persisted_state.workspace.clone())?;

        // A valid but empty snapshot is recoverable: the app always needs one
        // normal-browser group and one tab in order to create its first CEF view.
        if workspace.groups().is_empty() {
            workspace.create_group("group_main", GroupKind::NormalBrowser, None)?;
        }
        let has_tabs = workspace.groups().iter().any(|group| !group.tabs.is_empty());
        if !has_tabs {
            let group_id = workspace.groups()[0].id.clone();
            workspace.create_tab(&group_id, "tab_main", false)?;
        }

        if let Some(first_tab) = workspace
            .groups()
            .iter()
            .find_map(|group| group.tabs.first().map(|tab| tab.identity.id.clone()))
        {
            workspace.select_tab(&first_tab)?;
        }

        persisted_state.workspace = workspace.snapshot_for_persistence();
        state_store.save(&persisted_state)?;

        Ok(Self {
            workspace,
            recently_closed_tabs: Vec::new(),
            profiles_root,
            contexts: HashMap::new(),
            state_store,
            password_vault: PasswordVaultStore::new(app_data.join("password-vault.json")),
            persisted_state,
        })
    }

    /// Access the in-memory workspace. Call `save` after a compound mutation.
    pub fn workspace_mut(&mut self) -> &mut BrowserWorkspace {
        &mut self.workspace
    }

    pub fn workspace(&self) -> &BrowserWorkspace {
        &self.workspace
    }

    /// Access the encrypted password vault manager. Its unlocked key remains
    /// process-local and the store automatically locks after inactivity.
    pub fn password_vault(&self) -> &PasswordVaultStore {
        &self.password_vault
    }

    pub fn create_named_group(
        &mut self,
        kind: GroupKind,
        domain: Option<String>,
        name: &str,
        color: Option<&str>,
    ) -> Result<String, Box<dyn Error>> {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let sequence = NEXT_GROUP_ID.fetch_add(1, Ordering::Relaxed);
        let group_id = format!("group_custom_{timestamp:x}_{sequence:x}");
        self.workspace.create_group(group_id.clone(), kind, domain)?;
        self.workspace.rename_group(&group_id, name)?;
        self.workspace.set_group_color(&group_id, color)?;
        self.save()?;
        Ok(group_id)
    }

    pub fn rename_group(&mut self, group_id: &str, name: &str) -> Result<(), Box<dyn Error>> {
        self.workspace.rename_group(group_id, name)?;
        self.save()
    }

    pub fn set_group_color(
        &mut self,
        group_id: &str,
        color: Option<&str>,
    ) -> Result<(), Box<dyn Error>> {
        self.workspace.set_group_color(group_id, color)?;
        self.save()
    }

    pub fn create_tab_in_group(
        &mut self,
        group_id: &str,
        anonymous: bool,
    ) -> Result<String, Box<dyn Error>> {
        let tab_id = next_tab_id();
        self.workspace.create_tab(group_id, tab_id.clone(), anonymous)?;
        self.workspace.select_tab(&tab_id)?;
        self.save()?;
        Ok(tab_id)
    }


    pub fn create_group(
        &mut self,
        group_id: impl Into<String>,
        kind: GroupKind,
        domain: Option<String>,
    ) -> Result<(), Box<dyn Error>> {
        self.workspace.create_group(group_id, kind, domain)?;
        self.save()
    }

    pub fn close_group(&mut self, group_id: &str) -> Result<(), Box<dyn Error>> {
        self.workspace.close_group(group_id)?;
        self.save()
    }

    pub fn create_tab(
        &mut self,
        group_id: &str,
        tab_id: impl Into<String>,
        anonymous: bool,
    ) -> Result<(), Box<dyn Error>> {
        self.workspace.create_tab(group_id, tab_id, anonymous)?;
        self.save()
    }

    /// Create a new isolated session group for a web page and add its first tab.
    ///
    /// The group is scoped to the page's host. Every tab in an isolated group
    /// receives its own persistent Chromium partition, separate from the shared
    /// normal-browser profile and from other isolated groups.
    pub fn create_isolated_group_tab(
        &mut self,
        url: &str,
        title: &str,
    ) -> Result<(String, String), Box<dyn Error>> {
        let parsed = session_browser_core::core::security::parse_web_url(url)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, format!("invalid isolated-group URL: {error:?}")))?;
        let domain = parsed
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "isolated group requires a website host"))?
            .to_owned();
        let group_id = next_isolated_group_id();
        self.workspace.create_group(
            group_id.clone(),
            GroupKind::Isolated,
            Some(domain),
        )?;

        let tab_id = next_tab_id();
        self.workspace.create_tab(&group_id, tab_id.clone(), false)?;
        self.workspace.update_tab_navigation(&tab_id, Some(url.to_owned()), title)?;
        self.workspace.select_tab(&tab_id)?;
        self.save()?;
        Ok((group_id, tab_id))
    }

    /// Create a new tab in the same group as an existing tab, then activate it.
    /// The caller decides whether it becomes a separate native window or view.
    pub fn create_sibling_tab(
        &mut self,
        source_tab_id: &str,
        anonymous: bool,
    ) -> Result<String, Box<dyn Error>> {
        let group_id = self
            .workspace
            .groups()
            .iter()
            .find(|group| group.tabs.iter().any(|tab| tab.identity.id == source_tab_id))
            .map(|group| group.id.clone())
            .ok_or(WorkspaceError::TabNotFound)?;
        let tab_id = next_tab_id();
        self.workspace.create_tab(&group_id, tab_id.clone(), anonymous)?;
        self.workspace.select_tab(&tab_id)?;
        self.save()?;
        Ok(tab_id)
    }

    /// Select a tab. Active selection is deliberately not restored between launches.
    pub fn select_tab(&mut self, tab_id: &str) -> Result<(), WorkspaceError> {
        self.workspace.select_tab(tab_id)
    }

    /// Persist the new order of all tabs in a workspace group.
    pub fn reorder_tabs(
        &mut self,
        group_id: &str,
        ordered_tab_ids: &[String],
    ) -> Result<(), Box<dyn Error>> {
        self.workspace.reorder_tabs(group_id, ordered_tab_ids)?;
        self.save()
    }

    /// Persist pin state and group-relative position for a browser tab.
    pub fn set_tab_pinned(&mut self, tab_id: &str, pinned: bool) -> Result<(), Box<dyn Error>> {
        self.workspace.set_tab_pinned(tab_id, pinned)?;
        self.save()
    }

    pub fn is_tab_pinned(&self, tab_id: &str) -> bool {
        self.workspace.tab(tab_id).is_some_and(|tab| tab.pinned)
    }

    pub fn update_tab_navigation(
        &mut self,
        tab_id: &str,
        url: Option<String>,
        title: impl Into<String>,
    ) -> Result<(), Box<dyn Error>> {
        self.workspace.update_tab_navigation(tab_id, url, title)?;
        self.save()
    }

    /// Persist the current address/title and append a safe HTTP(S) history entry.
    pub fn record_tab_navigation(
        &mut self,
        tab_id: &str,
        url: String,
        title: impl Into<String>,
        visited_at: i64,
    ) -> Result<(), Box<dyn Error>> {
        let title = title.into();
        self.workspace
            .update_tab_navigation(tab_id, Some(url.clone()), title.clone())?;
        // Anonymous tabs must not leave their URLs or titles in the durable
        // history, even though their in-memory navigation metadata is updated.
        let anonymous = self
            .workspace
            .tab(tab_id)
            .is_some_and(|tab| tab.identity.anonymous);
        if !anonymous {
            self.persisted_state
                .library
                .history
                .record(&url, &title, visited_at)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("invalid history entry: {error:?}")))?;
        }
        self.save()
    }

    /// Add a validated bookmark and persist the updated library.
    pub fn add_bookmark(&mut self, bookmark: Bookmark) -> Result<(), Box<dyn Error>> {
        self.persisted_state
            .library
            .bookmarks
            .add(bookmark)
            .map_err(library_error)?;
        self.save()
    }

    /// Edit a bookmark in place, retaining its stable ID and ordering.
    pub fn update_bookmark(&mut self, bookmark: Bookmark) -> Result<(), Box<dyn Error>> {
        self.persisted_state
            .library
            .bookmarks
            .update(bookmark)
            .map_err(library_error)?;
        self.save()
    }

    /// Remove a bookmark record. This never changes the destination page.
    pub fn remove_bookmark(&mut self, id: &str) -> Result<Bookmark, Box<dyn Error>> {
        let removed = self
            .persisted_state
            .library
            .bookmarks
            .remove(id)
            .map_err(library_error)?;
        self.save()?;
        Ok(removed)
    }

    /// Reorder bookmarks after validating that every current ID appears once.
    pub fn reorder_bookmarks(&mut self, ids: &[String]) -> Result<(), Box<dyn Error>> {
        self.persisted_state
            .library
            .bookmarks
            .reorder(ids)
            .map_err(library_error)?;
        self.save()
    }

    /// Return merged address-bar suggestions with bookmarks ahead of history.
    pub fn library_suggestions(&self, query: &str, limit: usize) -> Vec<LibrarySuggestion> {
        self.persisted_state.library.suggestions(query, limit)
    }

    /// Remove a single history entry and persist the updated library.
    pub fn remove_history_entry(&mut self, url: &str) -> Result<bool, Box<dyn Error>> {
        let removed = self.persisted_state.library.history.remove(url);
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// Clear all browsing history while keeping bookmarks and downloads intact.
    pub fn clear_history(&mut self) -> Result<usize, Box<dyn Error>> {
        let removed = self.persisted_state.library.history.as_slice().len();
        if removed > 0 {
            self.persisted_state.library.history.clear();
            self.save()?;
        }
        Ok(removed)
    }

    /// Clear history from a Unix timestamp (inclusive), preserving older visits.
    pub fn clear_history_since(&mut self, since: i64) -> Result<usize, Box<dyn Error>> {
        let removed = self
            .persisted_state
            .library
            .history
            .clear_since(since)
            .map_err(library_error)?;
        if removed > 0 {
            self.save()?;
        }
        Ok(removed)
    }

    /// Remove download metadata without deleting a completed file on disk.
    pub fn remove_download_record(&mut self, id: &str) -> Result<bool, Box<dyn Error>> {
        let removed = self.persisted_state.library.downloads.remove(id);
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// Clear completed, failed and cancelled records but retain active transfers.
    pub fn clear_finished_downloads(&mut self) -> Result<usize, Box<dyn Error>> {
        let removed = self.persisted_state.library.downloads.clear_finished();
        if removed > 0 {
            self.save()?;
        }
        Ok(removed)
    }

    /// Persist validated CEF download metadata in the application-owned library.
    /// Persist the visible lifecycle state after a pause/resume/cancel command.
    pub fn set_download_status(
        &mut self,
        id: &str,
        status: session_browser_core::data::DownloadStatus,
    ) -> Result<(), Box<dyn Error>> {
        let mut record = self.persisted_state.library.downloads.as_slice()
            .iter()
            .find(|record| record.id == id)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "download record was not found"))?;
        record.status = status;
        self.persisted_state.library.downloads.upsert(record).map_err(library_error)?;
        self.save()
    }

    pub fn record_download(&mut self, record: DownloadRecord) -> Result<(), Box<dyn Error>> {
        self.persisted_state
            .library
            .downloads
            .upsert(record)
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid download record: {error:?}"),
                )
            })?;
        self.save()
    }

    /// Update a tab title and the matching history row without changing the
    /// original visit timestamp. If the address event has not arrived yet,
    /// create the history row as a safe fallback.
    pub fn update_tab_title_and_history(
        &mut self,
        tab_id: &str,
        url: &str,
        title: impl Into<String>,
        visited_at: i64,
    ) -> Result<(), Box<dyn Error>> {
        let title = title.into();
        self.workspace.update_tab_title(tab_id, title.clone())?;

        if !self.is_anonymous_tab(tab_id) {
            let updated = self
                .persisted_state
                .library
                .history
                .update_title(url, &title)
                .map_err(library_error)?;
            if !updated {
                self.persisted_state
                    .library
                    .history
                    .record(url, &title, visited_at)
                    .map_err(library_error)?;
            }
        }

        self.save()
    }

    pub fn update_tab_title(
        &mut self,
        tab_id: &str,
        title: impl Into<String>,
    ) -> Result<(), Box<dyn Error>> {
        self.workspace.update_tab_title(tab_id, title)?;
        self.save()
    }

    /// Close a tab and release our CEF context reference if no tab uses its partition.
    /// Persistent profile directories remain; anonymous profiles never touch disk.
    /// Close a tab, retaining a bounded in-memory entry for Ctrl+Shift+T.
    /// Anonymous tabs are never added to the reopen stack.
    pub fn close_tab(&mut self, tab_id: &str) -> Result<(), Box<dyn Error>> {
        let group_id = self
            .workspace
            .groups()
            .iter()
            .find(|group| group.tabs.iter().any(|tab| tab.identity.id == tab_id))
            .map(|group| group.id.clone())
            .ok_or(WorkspaceError::TabNotFound)?;
        let profile = self.workspace.profile_for_tab(tab_id)?;
        let removed = self.workspace.close_tab(tab_id)?;

        if !removed.identity.anonymous {
            self.recently_closed_tabs.push(ClosedTabRecord {
                group_id,
                tab_id: removed.identity.id,
                url: removed.url,
                title: removed.title,
            });
            if self.recently_closed_tabs.len() > 25 {
                self.recently_closed_tabs.remove(0);
            }
        }

        let still_used = self.workspace.groups().iter().any(|group| {
            group.tabs.iter().any(|tab| {
                self.workspace
                    .profile_for_tab(&tab.identity.id)
                    .is_ok_and(|remaining| remaining.partition_name == profile.partition_name)
            })
        });
        if !still_used {
            self.contexts.remove(&profile.partition_name);
        }
        self.save()
    }

    /// Restore the most recently closed regular tab, reusing its stable profile ID.
    /// The stack is deliberately in memory only, and therefore never restores after
    /// the browser process exits.
    pub fn reopen_last_closed_tab(&mut self) -> Result<Option<String>, Box<dyn Error>> {
        while let Some(closed) = self.recently_closed_tabs.pop() {
            if self.workspace.group(&closed.group_id).is_none()
                || self.workspace.tab(&closed.tab_id).is_some()
            {
                continue;
            }

            self.workspace
                .create_tab(&closed.group_id, closed.tab_id.clone(), false)?;
            self.workspace.update_tab_navigation(
                &closed.tab_id,
                closed.url,
                closed.title,
            )?;
            self.workspace.select_tab(&closed.tab_id)?;
            self.save()?;
            return Ok(Some(closed.tab_id));
        }

        Ok(None)
    }

    /// Unknown tabs are treated as anonymous to avoid persisting orphaned data.
    pub fn is_anonymous_tab(&self, tab_id: &str) -> bool {
        self.workspace
            .tab(tab_id)
            .map_or(true, |tab| tab.identity.anonymous)
    }

    pub fn active_tab_id(&self) -> Option<&str> {
        self.workspace.active_tab_id()
    }

    /// Return the ordered, persistent tab metadata for the group containing a tab.
    /// Anonymous tabs are never returned by this restoration API.
    pub fn group_id_for_tab(&self, tab_id: &str) -> Result<String, WorkspaceError> {
        self.workspace
            .groups()
            .iter()
            .find(|group| group.tabs.iter().any(|tab| tab.identity.id == tab_id))
            .map(|group| group.id.clone())
            .ok_or(WorkspaceError::TabNotFound)
    }

    pub fn tabs_in_group_for(
        &self,
        tab_id: &str,
    ) -> Result<Vec<(String, Option<String>, String)>, WorkspaceError> {
        let group = self
            .workspace
            .groups()
            .iter()
            .find(|group| group.tabs.iter().any(|tab| tab.identity.id == tab_id))
            .ok_or(WorkspaceError::TabNotFound)?;
        Ok(group
            .tabs
            .iter()
            .filter(|tab| !tab.identity.anonymous)
            .map(|tab| (tab.identity.id.clone(), tab.url.clone(), tab.title.clone()))
            .collect())
    }

    pub fn tab_url(&self, tab_id: &str) -> Option<&str> {
        self.workspace.tab(tab_id)?.url.as_deref()
    }

    pub fn tab_title(&self, tab_id: &str) -> Option<&str> {
        Some(self.workspace.tab(tab_id)?.title.as_str())
    }

    /// Toggle a regular web page in the persistent bookmark library.
    /// Unknown and anonymous tabs are rejected so private data cannot leak.
    pub fn toggle_bookmark(
        &mut self,
        tab_id: &str,
        bookmark_id: &str,
        url: &str,
        title: &str,
    ) -> Result<bool, Box<dyn Error>> {
        if self.is_anonymous_tab(tab_id) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "bookmarks cannot be changed from an anonymous tab",
            ).into());
        }

        session_browser_core::core::security::parse_web_url(url)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, format!("invalid bookmark URL: {error:?}")))?;

        if let Some(existing_id) = self
            .persisted_state
            .library
            .bookmarks
            .by_url(url)
            .map(|bookmark| bookmark.id.clone())
        {
            self.persisted_state
                .library
                .bookmarks
                .remove(&existing_id)
                .map_err(library_error)?;
            self.save()?;
            Ok(false)
        } else {
            self.add_bookmark(Bookmark {
                id: bookmark_id.to_owned(),
                title: title.to_owned(),
                url: url.to_owned(),
                folder: None,
            })?;
            Ok(true)
        }
    }

    pub fn navigation_policy(&self, tab_id: &str) -> Result<GroupNavigationPolicy, WorkspaceError> {
        self.workspace.navigation_policy(tab_id)
    }

    /// Persist the complete validated state using atomic replacement + recovery copies.
    pub fn save(&mut self) -> Result<(), Box<dyn Error>> {
        self.persisted_state.schema_version = APPLICATION_STATE_VERSION;
        self.persisted_state.workspace = self.workspace.snapshot_for_persistence();
        self.persisted_state.validate_and_normalize().map_err(|error| {
            io::Error::new(io::ErrorKind::InvalidData, format!("refusing to save invalid browser state: {error:?}"))
        })?;
        self.state_store.save(&self.persisted_state)?;
        Ok(())
    }

    pub fn settings(&self) -> &BrowserSettings {
        &self.persisted_state.settings
    }

    pub fn settings_mut(&mut self) -> &mut BrowserSettings {
        &mut self.persisted_state.settings
    }

    /// Read the effective zoom for a page URL.
    pub fn zoom_for_url(&self, url: &str) -> f32 {
        self.persisted_state.settings.zoom_for_url(url)
    }

    /// Persist the zoom override for one canonical HTTP(S) origin.
    pub fn set_site_zoom(&mut self, url: &str, ratio: f32) -> Result<(), Box<dyn Error>> {
        if !self.persisted_state.settings.set_site_zoom(url, ratio) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "site zoom requires a safe HTTP(S) URL and finite ratio",
            )
            .into());
        }
        self.save()
    }

    /// Set a browser-wide permission fallback. Ask restores the safe default.
    pub fn set_permission_default(
        &mut self,
        permission: PermissionName,
        value: PermissionDefault,
    ) -> Result<(), Box<dyn Error>> {
        self.persisted_state
            .settings
            .set_permission_default(permission, value);
        self.save()
    }

    /// Set one group's permission fallback without altering site-specific rules.
    pub fn set_group_permission_default(
        &mut self,
        group_id: &str,
        permission: PermissionName,
        value: PermissionDefault,
    ) -> Result<(), Box<dyn Error>> {
        self.workspace
            .set_group_permission_default(group_id, permission, value)?;
        self.save()
    }

    /// Remove persisted site permission rules for the group that owns a tab.
    pub fn clear_site_permissions(
        &mut self,
        tab_id: &str,
        origin: &str,
    ) -> Result<usize, Box<dyn Error>> {
        if canonical_origin(origin).as_deref() != Some(origin) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "site origin is not canonical").into());
        }
        // Resolve the tab scope before touching CEF, so an anonymous or stale tab
        // cannot cause even an ephemeral request-context mutation.
        let session_key = self.permission_session_key(tab_id)?;
        // Clear Chromium's cached content settings as well as our workspace rules;
        // otherwise an old grant could survive after the browser-level reset.
        for permission in SITE_PERMISSION_NAMES {
            self.set_cef_site_permission(tab_id, origin, *permission, None)?;
        }
        let removed = self.persisted_state.permissions.remove_origin(&session_key, origin);
        if removed > 0 {
            self.save()?;
        }
        Ok(removed)
    }

    fn permission_session_key(&self, tab_id: &str) -> Result<String, Box<dyn Error>> {
        if self.is_anonymous_tab(tab_id) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "anonymous tabs cannot read or change persistent site permissions",
            ).into());
        }
        let group = self
            .workspace
            .groups()
            .iter()
            .find(|group| group.tabs.iter().any(|tab| tab.identity.id == tab_id))
            .ok_or(WorkspaceError::TabNotFound)?;
        // Normal tabs share the group's request context; isolated tabs own one.
        Ok(match group.kind {
            GroupKind::NormalBrowser => format!("psb_{}", group.id),
            GroupKind::Isolated => format!("psb_{tab_id}"),
        })
    }

    /// Resolve the inherited policy for a permission: site, then group, then browser.
    /// Ask is returned only when neither scope contains an explicit fallback.
    pub fn permission_default(
        &self,
        tab_id: &str,
        permission: PermissionName,
    ) -> PermissionDefault {
        let group = self
            .workspace
            .groups()
            .iter()
            .find(|group| group.tabs.iter().any(|tab| tab.identity.id == tab_id));
        group
            .and_then(|group| group.permission_defaults.get(&permission).copied())
            .unwrap_or_else(|| self.persisted_state.settings.permission_default(permission))
    }

    /// Read one explicit permission decision. Missing decisions are denied by CEF.
    pub fn site_permission(
        &self,
        tab_id: &str,
        origin: &str,
        permission: PermissionName,
    ) -> Option<PermissionDecision> {
        let session_key = self.permission_session_key(tab_id).ok()?;
        self.persisted_state.permissions.get(&session_key, origin, permission)
    }

    /// Read every permission displayed in the per-site permission manager.
    pub fn site_permissions(
        &self,
        tab_id: &str,
        origin: &str,
    ) -> Vec<(PermissionName, Option<PermissionDecision>)> {
        SITE_PERMISSION_NAMES
            .iter()
            .copied()
            .map(|permission| (permission, self.site_permission(tab_id, origin, permission)))
            .collect()
    }

    /// Save a site permission and mirror it to Chromium's profile content settings.
    /// This method is called from CEF's UI thread so the request-context API is safe.
    pub fn set_site_permission(
        &mut self,
        tab_id: &str,
        origin: &str,
        permission: PermissionName,
        decision: PermissionDecision,
    ) -> Result<(), Box<dyn Error>> {
        if canonical_origin(origin).as_deref() != Some(origin) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "site origin is not canonical").into());
        }
        let session_key = self.permission_session_key(tab_id)?;
        if !self.persisted_state.permissions.set(&session_key, origin, permission, decision) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "site permission rule was rejected").into());
        }
        self.set_cef_site_permission(tab_id, origin, permission, Some(decision))?;
        self.save()
    }

    /// Remove one site permission rule and restore Chromium's default for it.
    pub fn clear_site_permission(
        &mut self,
        tab_id: &str,
        origin: &str,
        permission: PermissionName,
    ) -> Result<bool, Box<dyn Error>> {
        if canonical_origin(origin).as_deref() != Some(origin) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "site origin is not canonical").into());
        }
        let session_key = self.permission_session_key(tab_id)?;
        self.set_cef_site_permission(tab_id, origin, permission, None)?;
        let removed = self.persisted_state.permissions.remove(&session_key, origin, permission);
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    fn set_cef_site_permission(
        &mut self,
        tab_id: &str,
        origin: &str,
        permission: PermissionName,
        decision: Option<PermissionDecision>,
    ) -> Result<(), Box<dyn Error>> {
        let Some(content_type) = cef_content_setting_type(permission) else {
            return Ok(());
        };
        let origin = CefString::from(origin);
        let value = match decision {
            Some(PermissionDecision::Allow) => ContentSettingValues::ALLOW,
            Some(PermissionDecision::Deny) => ContentSettingValues::BLOCK,
            None => ContentSettingValues::DEFAULT,
        };
        let request_context = self.context_for_tab(tab_id)?;
        request_context.set_content_setting(
            Some(&origin),
            Some(&origin),
            content_type,
            value,
        );
        Ok(())
    }

    pub fn permissions(&self) -> &PermissionStore {
        &self.persisted_state.permissions
    }

    pub fn permissions_mut(&mut self) -> &mut PermissionStore {
        &mut self.persisted_state.permissions
    }

    pub fn accounts(&self) -> &AccountStore {
        &self.persisted_state.accounts
    }

    pub fn accounts_mut(&mut self) -> &mut AccountStore {
        &mut self.persisted_state.accounts
    }

    /// Add a browser identity profile and persist the updated state.
    /// Password material is deliberately not accepted by this method.
    pub fn add_account(&mut self, account: Account) -> Result<(), Box<dyn Error>> {
        self.persisted_state.accounts.add(account).map_err(|error| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("invalid account profile: {error:?}"))
        })?;
        self.save()
    }

    /// Update the display name and username of an existing browser identity.
    /// Opaque encrypted password material is preserved from the stored record.
    pub fn update_account(
        &mut self,
        id: &str,
        name: String,
        username: String,
    ) -> Result<(), Box<dyn Error>> {
        let existing = self.persisted_state.accounts.as_slice()
            .iter()
            .find(|account| account.id == id)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "account profile was not found"))?;
        let mut updated = existing;
        updated.name = name;
        updated.username = username;
        self.persisted_state.accounts.update(updated).map_err(|error| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("invalid account profile: {error:?}"))
        })?;
        self.save()
    }

    /// Remove one browser identity profile.
    pub fn remove_account(&mut self, id: &str) -> Result<Account, Box<dyn Error>> {
        let removed = self.persisted_state.accounts.remove(id).map_err(|error| {
            io::Error::new(io::ErrorKind::NotFound, format!("account profile was not found: {error:?}"))
        })?;
        self.save()?;
        Ok(removed)
    }

    pub fn library(&self) -> &BrowserLibrary {
        &self.persisted_state.library
    }

    pub fn library_mut(&mut self) -> &mut BrowserLibrary {
        &mut self.persisted_state.library
    }

    /// Get or create a CEF request context assigned to the tab's profile.
    /// Persistent profiles have dedicated cache directories; anonymous tabs have none.
    pub fn context_for_tab(&mut self, tab_id: &str) -> Result<&mut RequestContext, Box<dyn Error>> {
        let profile = self.workspace.profile_for_tab(tab_id)?;
        if !self.contexts.contains_key(&profile.partition_name) {
            let cache_path = if profile.persistent {
                let profile_path = self.profiles_root.join(&profile.partition_name);
                std::fs::create_dir_all(&profile_path)?;
                profile_path.to_string_lossy().into_owned()
            } else {
                String::new()
            };

            let persist_session_cookies =
                profile.persistent && self.persisted_state.settings.keep_signed_in;
            let settings = RequestContextSettings {
                cache_path: CefString::from(cache_path.as_str()),
                persist_session_cookies: i32::from(persist_session_cookies as u8),
                ..Default::default()
            };
            let context = request_context_create_context(Some(&settings), None)
                .ok_or_else(|| io::Error::other("CEF failed to create a request context"))?;
            self.contexts.insert(profile.partition_name.clone(), context);
        }

        self.contexts
            .get_mut(&profile.partition_name)
            .ok_or_else(|| io::Error::other("CEF request context was not retained").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tab_ids_are_unique_and_valid() {
        let first = next_tab_id();
        let second = next_tab_id();
        assert_ne!(first, second);
        assert!(first.starts_with("tab_"));
        assert!(first.len() <= 96);
        assert!(first
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')));
    }
}
