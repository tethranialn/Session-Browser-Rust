//! CEF request-context lifecycle backed by Session Browser workspace identities.

use cef::*;
use session_browser_core::{
    GroupKind,
    navigation::GroupNavigationPolicy,
    workspace::{BrowserWorkspace, WorkspaceError},
};
use std::{collections::HashMap, error::Error, io, path::PathBuf};

pub struct SessionContext {
    workspace: BrowserWorkspace,
    profiles_root: PathBuf,
    contexts: HashMap<String, RequestContext>,
}

impl SessionContext {
    /// Create the first normal-browser group and one dormant tab.
    ///
    /// Profile data is stored separately from the existing Electron profile.
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let profiles_root = profile_root()?;
        std::fs::create_dir_all(&profiles_root)?;

        let mut workspace = BrowserWorkspace::default();
        workspace.create_group("group_main", GroupKind::NormalBrowser, None)?;
        workspace.create_tab("group_main", "tab_main", false)?;

        Ok(Self {
            workspace,
            profiles_root,
            contexts: HashMap::new(),
        })
    }

    /// Access the in-memory workspace so future tab and group commands can
    /// update the same source of truth used for profile selection.
    pub fn workspace_mut(&mut self) -> &mut BrowserWorkspace {
        &mut self.workspace
    }

    /// Add a normal-browser or isolated group to the workspace.
    pub fn create_group(
        &mut self,
        group_id: impl Into<String>,
        kind: GroupKind,
        domain: Option<String>,
    ) -> Result<(), WorkspaceError> {
        self.workspace.create_group(group_id, kind, domain)
    }

    /// Add a dormant tab. Its CEF request context will be created on activation.
    pub fn create_tab(
        &mut self,
        group_id: &str,
        tab_id: impl Into<String>,
        anonymous: bool,
    ) -> Result<(), WorkspaceError> {
        self.workspace.create_tab(group_id, tab_id, anonymous)
    }

    /// Select a tab without creating its CEF view until the application activates it.
    pub fn select_tab(&mut self, tab_id: &str) -> Result<(), WorkspaceError> {
        self.workspace.select_tab(tab_id)
    }

    /// Close a tab and release its CEF context when no remaining tab uses it.
    ///
    /// Persistent profile directories remain on disk so the user's authentication
    /// state survives closing and reopening a regular tab. Anonymous contexts are
    /// memory-only and are dropped when their tab is closed.
    pub fn close_tab(&mut self, tab_id: &str) -> Result<(), Box<dyn Error>> {
        let profile = self.workspace.profile_for_tab(tab_id)?;
        self.workspace.close_tab(tab_id)?;

        let mut profile_is_still_used = false;
        for group in self.workspace.groups() {
            for tab in &group.tabs {
                let remaining_profile = self.workspace.profile_for_tab(&tab.identity.id)?;
                if remaining_profile.partition_name == profile.partition_name {
                    profile_is_still_used = true;
                    break;
                }
            }
            if profile_is_still_used {
                break;
            }
        }

        if !profile_is_still_used {
            self.contexts.remove(&profile.partition_name);
        }

        Ok(())
    }

    /// The currently selected tab, if any.
    pub fn active_tab_id(&self) -> Option<&str> {
        self.workspace.active_tab_id()
    }

    /// Return the engine-independent navigation policy for a browser tab.
    pub fn navigation_policy(&self, tab_id: &str) -> Result<GroupNavigationPolicy, WorkspaceError> {
        self.workspace.navigation_policy(tab_id)
    }

    /// Get or create the CEF request context assigned to a tab.
    ///
    /// Persistent profiles receive a dedicated directory. Anonymous profiles
    /// use an empty cache path and never write their browsing data to disk.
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

            let settings = RequestContextSettings {
                cache_path: CefString::from(cache_path.as_str()),
                persist_session_cookies: i32::from(profile.persistent as u8),
                ..Default::default()
            };
            let context = request_context_create_context(Some(&settings), None)
                .ok_or_else(|| io::Error::other("CEF failed to create a request context"))?;
            self.contexts
                .insert(profile.partition_name.clone(), context);
        }

        self.contexts
            .get_mut(&profile.partition_name)
            .ok_or_else(|| io::Error::other("CEF request context was not retained").into())
    }
}

fn profile_root() -> Result<PathBuf, Box<dyn Error>> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is not set"))?;

    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?
        .join("Library")
        .join("Application Support");

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".local").join("share"))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "neither XDG_DATA_HOME nor HOME is set",
            )
        })?;

    Ok(base.join("Session Browser").join("Rust").join("Profiles"))
}
