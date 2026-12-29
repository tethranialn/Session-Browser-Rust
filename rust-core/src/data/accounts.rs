//! Account metadata. Secrets remain opaque encrypted values and are never
//! represented as plaintext fields in the persisted account model.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_ACCOUNTS: usize = 2_000;
pub const MAX_ACCOUNT_TEXT: usize = 160;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub username: String,
    #[serde(default)]
    pub encrypted_password: Option<String>,
    #[serde(default)]
    pub has_password: bool,
}

impl Account {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        username: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            username: username.into(),
            encrypted_password: None,
            has_password: false,
        }
    }

    /// Create an export copy. Password ciphertext is opt-in and never promoted into plaintext.
    pub fn export_copy(&self, include_encrypted_passwords: bool) -> Self {
        let mut copy = self.clone();
        if !include_encrypted_passwords {
            copy.encrypted_password = None;
            copy.has_password = false;
        }
        copy
    }

    pub fn normalize(&mut self) {
        self.name = clean_text(&self.name);
        self.username = clean_text(&self.username);
        if self.name.is_empty() || self.username.is_empty() {
            self.has_password = false;
            self.encrypted_password = None;
        } else {
            self.has_password = self
                .encrypted_password
                .as_ref()
                .is_some_and(|value| !value.is_empty());
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountStore(Vec<Account>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountError {
    InvalidId,
    DuplicateId,
    NotFound,
    LimitReached,
    InvalidAccount,
}

impl AccountStore {
    pub fn as_slice(&self) -> &[Account] {
        &self.0
    }

    pub fn add(&mut self, mut account: Account) -> Result<(), AccountError> {
        if !valid_id(&account.id) {
            return Err(AccountError::InvalidId);
        }
        if self.0.iter().any(|entry| entry.id == account.id) {
            return Err(AccountError::DuplicateId);
        }
        if self.0.len() >= MAX_ACCOUNTS {
            return Err(AccountError::LimitReached);
        }
        account.normalize();
        if account.name.is_empty() || account.username.is_empty() {
            return Err(AccountError::InvalidAccount);
        }
        self.0.push(account);
        Ok(())
    }

    pub fn update(&mut self, mut account: Account) -> Result<(), AccountError> {
        if !valid_id(&account.id) {
            return Err(AccountError::InvalidId);
        }
        let Some(existing) = self.0.iter_mut().find(|entry| entry.id == account.id) else {
            return Err(AccountError::NotFound);
        };
        account.normalize();
        if account.name.is_empty() || account.username.is_empty() {
            return Err(AccountError::InvalidAccount);
        }
        *existing = account;
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<Account, AccountError> {
        let index = self
            .0
            .iter()
            .position(|entry| entry.id == id)
            .ok_or(AccountError::NotFound)?;
        Ok(self.0.remove(index))
    }

    pub fn normalize(&mut self) -> Result<(), AccountError> {
        if self.0.len() > MAX_ACCOUNTS {
            return Err(AccountError::LimitReached);
        }
        let mut ids = BTreeSet::new();
        for account in &mut self.0 {
            if !valid_id(&account.id) || !ids.insert(account.id.clone()) {
                return Err(AccountError::DuplicateId);
            }
            account.normalize();
            if account.name.is_empty() || account.username.is_empty() {
                return Err(AccountError::InvalidAccount);
            }
        }
        Ok(())
    }
}

fn valid_id(value: &str) -> bool {
    value.len() <= 80
        && value.strip_prefix("account_").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
}

fn clean_text(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_ACCOUNT_TEXT)
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_require_unique_stable_ids_and_nonempty_identity_fields() {
        let mut accounts = AccountStore::default();
        accounts
            .add(Account::new("account_main", "Primary", "user@example.test"))
            .unwrap();
        assert_eq!(
            accounts.add(Account::new("account_main", "Other", "other@example.test")),
            Err(AccountError::DuplicateId)
        );
        assert_eq!(
            accounts.add(Account::new("../escape", "Bad", "user@example.test")),
            Err(AccountError::InvalidId)
        );
        assert_eq!(
            accounts.add(Account::new("account_empty", "", "user@example.test")),
            Err(AccountError::InvalidAccount)
        );
    }

    #[test]
    fn export_can_redact_encrypted_password_material() {
        let mut account = Account::new("account_main", "Primary", "user@example.test");
        account.encrypted_password = Some("opaque-ciphertext".into());
        account.has_password = true;
        let redacted = account.export_copy(false);
        assert!(redacted.encrypted_password.is_none());
        assert!(!redacted.has_password);
        assert_eq!(account.export_copy(true), account);
    }

    #[test]
    fn updates_and_deletes_are_explicit_and_report_missing_ids() {
        let mut accounts = AccountStore::default();
        accounts
            .add(Account::new("account_main", "Primary", "user@example.test"))
            .unwrap();
        let mut edited = Account::new("account_main", "Work", "work@example.test");
        edited.has_password = true;
        edited.encrypted_password = Some("cipher".into());
        accounts.update(edited).unwrap();
        assert_eq!(accounts.as_slice()[0].name, "Work");
        assert_eq!(
            accounts.remove("account_main").unwrap().username,
            "work@example.test"
        );
        assert_eq!(accounts.remove("missing"), Err(AccountError::NotFound));
    }
}
