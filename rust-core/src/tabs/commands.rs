//! Typed browser chrome actions used by tab-strip and context-menu adapters.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum BrowserCommand {
    NewTab {
        group_id: String,
    },
    CloseTab {
        tab_id: String,
    },
    ActivateTab {
        tab_id: String,
    },
    /// Apply a complete tab order for one group.
    ReorderTabs {
        group_id: String,
        ordered_tab_ids: Vec<String>,
    },
    NewGroup {
        name: String,
        domain: Option<String>,
    },
    CloseGroup {
        group_id: String,
    },
    Navigate {
        tab_id: String,
        url: String,
    },
    GoBack {
        tab_id: String,
    },
    GoForward {
        tab_id: String,
    },
    Reload {
        tab_id: String,
    },
    Home {
        tab_id: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutAction {
    NewTab,
    CloseTab,
    Back,
    Forward,
    Reload,
    FocusAddress,
    Home,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

pub fn resolve_shortcut(key: &str, modifiers: KeyModifiers) -> Option<ShortcutAction> {
    let key = key.to_ascii_lowercase();
    match (key.as_str(), modifiers.ctrl, modifiers.shift, modifiers.alt) {
        ("t", true, false, false) => Some(ShortcutAction::NewTab),
        ("w", true, false, false) => Some(ShortcutAction::CloseTab),
        ("l", true, false, false) => Some(ShortcutAction::FocusAddress),
        ("r", true, false, false) => Some(ShortcutAction::Reload),
        ("home", false, false, false) => Some(ShortcutAction::Home),
        ("left", true, false, false) => Some(ShortcutAction::Back),
        ("right", true, false, false) => Some(ShortcutAction::Forward),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorder_tabs_command_carries_a_complete_order() {
        let command = BrowserCommand::ReorderTabs {
            group_id: "group_main".to_owned(),
            ordered_tab_ids: vec![
                "tab_three".to_owned(),
                "tab_one".to_owned(),
                "tab_two".to_owned(),
            ],
        };

        let value = serde_json::to_value(command).unwrap();
        assert_eq!(value["command"], "reorder_tabs");
        assert_eq!(value["group_id"], "group_main");
        assert_eq!(
            value["ordered_tab_ids"],
            serde_json::json!(["tab_three", "tab_one", "tab_two"])
        );
    }

    #[test]
    fn browser_shortcuts_require_the_expected_modifiers() {
        assert_eq!(
            resolve_shortcut(
                "T",
                KeyModifiers {
                    ctrl: true,
                    ..Default::default()
                }
            ),
            Some(ShortcutAction::NewTab)
        );
        assert_eq!(
            resolve_shortcut(
                "w",
                KeyModifiers {
                    ctrl: true,
                    ..Default::default()
                }
            ),
            Some(ShortcutAction::CloseTab)
        );
        assert_eq!(
            resolve_shortcut(
                "t",
                KeyModifiers {
                    ctrl: true,
                    shift: true,
                    ..Default::default()
                }
            ),
            None
        );
        assert_eq!(
            resolve_shortcut(
                "left",
                KeyModifiers {
                    ctrl: true,
                    ..Default::default()
                }
            ),
            Some(ShortcutAction::Back)
        );
    }
}
