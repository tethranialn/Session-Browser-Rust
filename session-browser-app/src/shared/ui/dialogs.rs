//! Typed confirmation-dialog intents. UI rendering is deliberately separate
//! from the state mutation performed after confirmation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DialogIntent {
    CloseTab { tab_id: String },
    CloseGroup { group_id: String },
    RemoveAccount { account_id: String },
    ClearHistory,
    ImportBackup,
    RestoreProfile { partition_name: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogDecision {
    Confirm,
    Cancel,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfirmationDialog {
    pub title: String,
    pub message: String,
    pub intent: DialogIntent,
}

impl ConfirmationDialog {
    pub fn for_intent(intent: DialogIntent) -> Self {
        let (title, message) = match &intent {
            DialogIntent::CloseTab { .. } => ("Закрыть вкладку?", "Вкладка будет закрыта."),
            DialogIntent::CloseGroup { .. } => ("Закрыть группу?", "Все вкладки группы будут закрыты."),
            DialogIntent::RemoveAccount { .. } => ("Удалить аккаунт?", "Метаданные аккаунта будут удалены."),
            DialogIntent::ClearHistory => ("Очистить историю?", "История посещений будет удалена."),
            DialogIntent::ImportBackup => ("Импортировать резервную копию?", "Текущие данные могут быть заменены."),
            DialogIntent::RestoreProfile { .. } => ("Восстановить профиль?", "Данные выбранного профиля будут заменены."),
        };
        Self { title: title.into(), message: message.into(), intent }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_actions_have_explicit_typed_confirmation_intents() {
        let dialog = ConfirmationDialog::for_intent(DialogIntent::RemoveAccount {
            account_id: "account_main".into(),
        });
        assert_eq!(dialog.intent, DialogIntent::RemoveAccount { account_id: "account_main".into() });
        assert!(dialog.title.contains("Удалить"));
    }

    #[test]
    fn cancel_and_confirm_are_distinct_decisions() {
        assert_ne!(DialogDecision::Cancel, DialogDecision::Confirm);
    }
}
