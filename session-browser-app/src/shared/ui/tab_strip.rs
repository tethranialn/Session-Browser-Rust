//! Presentation model for the browser's tab and group strip.
use session_browser_core::{
    workspace::BrowserWorkspace,
    GroupKind,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabStripItem {
    pub group_id: String,
    pub group_kind: GroupKind,
    pub tab_id: String,
    pub title: String,
    pub url: Option<String>,
    pub active: bool,
    pub anonymous: bool,
    pub pinned: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TabStripModel {
    pub items: Vec<TabStripItem>,
}

impl TabStripModel {
    pub fn from_workspace(workspace: &BrowserWorkspace) -> Self {
        let active = workspace.active_tab_id();
        let items = workspace.groups().iter().flat_map(|group| {
            group.tabs.iter().map(move |tab| TabStripItem {
                group_id: group.id.clone(),
                group_kind: group.kind,
                tab_id: tab.identity.id.clone(),
                title: tab.title.clone(),
                url: tab.url.clone(),
                active: active == Some(tab.identity.id.as_str()),
                anonymous: tab.identity.anonymous,
                pinned: tab.pinned,
            })
        }).collect();
        Self { items }
    }

    pub fn activate(
        &self,
        workspace: &mut BrowserWorkspace,
        tab_id: &str,
    ) -> Result<(), session_browser_core::workspace::WorkspaceError> {
        if self.items.iter().any(|item| item.tab_id == tab_id) {
            workspace.select_tab(tab_id)
        } else {
            Err(session_browser_core::workspace::WorkspaceError::TabNotFound)
        }
    }

    pub fn close_active(
        &self,
        workspace: &mut BrowserWorkspace,
    ) -> Result<(), session_browser_core::workspace::WorkspaceError> {
        let id = workspace
            .active_tab_id()
            .map(str::to_owned)
            .ok_or(session_browser_core::workspace::WorkspaceError::TabNotFound)?;
        workspace.close_tab(&id)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_model_preserves_group_identity_private_badges_and_selection() {
        let mut workspace = BrowserWorkspace::default();
        workspace.create_group("group_main", GroupKind::NormalBrowser, None).unwrap();
        workspace.create_tab("group_main", "tab_regular", false).unwrap();
        workspace.create_tab("group_main", "tab_private", true).unwrap();
        workspace.update_tab_navigation("tab_regular", Some("https://example.com".into()), "Example").unwrap();
        workspace.select_tab("tab_private").unwrap();

        let model = TabStripModel::from_workspace(&workspace);
        assert_eq!(model.items.len(), 2);
        assert!(model.items[0].url.as_deref() == Some("https://example.com"));
        assert!(!model.items[0].anonymous);
        assert!(model.items[1].anonymous && model.items[1].active);
        assert!(!model.items[0].pinned && !model.items[1].pinned);
    }

    #[test]
    fn model_rejects_activation_of_a_tab_not_in_its_snapshot() {
        let mut workspace = BrowserWorkspace::default();
        workspace.create_group("group_main", GroupKind::NormalBrowser, None).unwrap();
        workspace.create_tab("group_main", "tab_one", false).unwrap();
        let model = TabStripModel::from_workspace(&workspace);
        assert_eq!(
            model.activate(&mut workspace, "tab_missing"),
            Err(session_browser_core::workspace::WorkspaceError::TabNotFound)
        );
    }
}
