//! Typed context-menu models for tabs, groups, links, and page content.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum ContextTarget {
    Tab { tab_id: String },
    Group { group_id: String },
    Link { url: String },
    Page,
    TextSelection { text: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextAction {
    NewTab,
    CloseTab,
    CloseGroup,
    Reload,
    GoBack,
    GoForward,
    CopyLink,
    OpenLinkInNewTab,
    BookmarkLink,
    CopySelection,
    SearchSelection,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextMenuItem {
    pub label: &'static str,
    pub action: ContextAction,
    pub enabled: bool,
}

pub fn context_menu_for(
    target: &ContextTarget,
    can_go_back: bool,
    can_go_forward: bool,
) -> Vec<ContextMenuItem> {
    let item = |label, action, enabled| ContextMenuItem {
        label,
        action,
        enabled,
    };
    match target {
        ContextTarget::Tab { .. } => vec![
            item("Новая вкладка", ContextAction::NewTab, true),
            item("Закрыть вкладку", ContextAction::CloseTab, true),
            item("Обновить", ContextAction::Reload, true),
        ],
        ContextTarget::Group { .. } => vec![
            item("Новая вкладка в группе", ContextAction::NewTab, true),
            item("Закрыть группу", ContextAction::CloseGroup, true),
        ],
        ContextTarget::Link { .. } => vec![
            item(
                "Открыть в новой вкладке",
                ContextAction::OpenLinkInNewTab,
                true,
            ),
            item("Добавить в закладки", ContextAction::BookmarkLink, true),
            item("Копировать ссылку", ContextAction::CopyLink, true),
        ],
        ContextTarget::TextSelection { .. } => vec![
            item("Копировать", ContextAction::CopySelection, true),
            item("Искать в Google", ContextAction::SearchSelection, true),
        ],
        ContextTarget::Page => vec![
            item("Назад", ContextAction::GoBack, can_go_back),
            item("Вперёд", ContextAction::GoForward, can_go_forward),
            item("Обновить", ContextAction::Reload, true),
            item("Новая вкладка", ContextAction::NewTab, true),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_context_menu_exposes_only_link_actions() {
        let items = context_menu_for(
            &ContextTarget::Link {
                url: "https://example.com".into(),
            },
            false,
            false,
        );
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|item| matches!(
            item.action,
            ContextAction::OpenLinkInNewTab | ContextAction::BookmarkLink | ContextAction::CopyLink
        )));
    }

    #[test]
    fn unavailable_history_navigation_items_are_disabled() {
        let items = context_menu_for(&ContextTarget::Page, false, true);
        assert!(
            !items
                .iter()
                .find(|item| item.action == ContextAction::GoBack)
                .unwrap()
                .enabled
        );
        assert!(
            items
                .iter()
                .find(|item| item.action == ContextAction::GoForward)
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn text_selection_menu_does_not_execute_script_or_page_commands() {
        let items = context_menu_for(
            &ContextTarget::TextSelection {
                text: "<script>".into(),
            },
            true,
            true,
        );
        assert!(items.iter().all(|item| matches!(
            item.action,
            ContextAction::CopySelection | ContextAction::SearchSelection
        )));
    }
}
