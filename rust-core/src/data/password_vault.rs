//! Encrypted local password vault. The on-disk envelope contains only
//! scrypt-derived AES-256-GCM ciphertext; credentials are exposed only after
//! an explicit unlock and metadata listings never include password values.
use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm,
    KeyInit,
    Nonce,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rand::{rngs::OsRng, RngCore};
use scrypt::{scrypt, Params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

pub const PASSWORD_VAULT_FORMAT: &str = "PSB-PASSWORD-VAULT";
pub const PASSWORD_VAULT_VERSION: u32 = 1;
pub const MAX_PASSWORD_VAULT_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_PASSWORD_VAULT_ENTRIES: usize = 10_000;
pub const MAX_PASSWORD_CSV_BYTES: usize = 20 * 1024 * 1024;
const SALT_BYTES: usize = 16;
const NONCE_BYTES: usize = 12;
const TAG_BYTES: usize = 16;
const KEY_BYTES: usize = 32;
const SCRYPT_LOG_N: u8 = 14;
const SCRYPT_R: u32 = 8;
const SCRYPT_P: u32 = 1;
const AAD: &[u8] = b"PSB-PASSWORD-VAULT:1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordVaultKdfParams {
    pub n: u32,
    pub r: u32,
    pub p: u32,
    pub key_length: u32,
}

impl Default for PasswordVaultKdfParams {
    fn default() -> Self {
        Self {
            n: 1 << SCRYPT_LOG_N,
            r: SCRYPT_R,
            p: SCRYPT_P,
            key_length: KEY_BYTES as u32,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordVaultEnvelope {
    pub format: String,
    pub version: u32,
    pub kdf: String,
    #[serde(rename = "kdfParams")]
    pub kdf_params: PasswordVaultKdfParams,
    pub salt: String,
    pub iv: String,
    pub tag: String,
    pub ciphertext: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PasswordVaultError {
    MasterPasswordTooShort,
    MasterPasswordTooLong,
    UnsupportedFormat,
    CorruptEnvelope,
    WrongPasswordOrCorruptData,
    InvalidOrigin,
    InvalidEntry,
    InvalidEntryId,
    DuplicateEntryId,
    EntryNotFound,
    EntryLimitReached,
    VaultLocked,
    CsvTooLarge,
    CsvMalformed,
    CsvMissingColumns,
    CsvNoCredentials,
    CsvTooManyRows,
    CryptoFailure,
    PayloadTooLarge,
}

impl std::fmt::Display for PasswordVaultError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::MasterPasswordTooShort => "master password must contain at least 10 characters",
            Self::MasterPasswordTooLong => "master password is too long",
            Self::UnsupportedFormat => "password vault format is not supported",
            Self::CorruptEnvelope => "password vault file is corrupt",
            Self::WrongPasswordOrCorruptData => "wrong master password or damaged vault data",
            Self::InvalidOrigin => "only HTTP and HTTPS website origins are allowed",
            Self::InvalidEntry => "password entry fields are invalid",
            Self::InvalidEntryId => "password entry identifier is invalid",
            Self::DuplicateEntryId => "password entry identifier already exists",
            Self::EntryNotFound => "password entry was not found",
            Self::EntryLimitReached => "password vault reached its 10,000 entry limit",
            Self::VaultLocked => "password vault is locked",
            Self::CsvTooLarge => "password CSV file exceeds 20 MiB",
            Self::CsvMalformed => "password CSV file has malformed quoting",
            Self::CsvMissingColumns => "password CSV must contain URL and Password columns",
            Self::CsvNoCredentials => "password CSV contains no importable credentials",
            Self::CsvTooManyRows => "password CSV exceeds 10,000 data rows",
            Self::CryptoFailure => "password vault cryptographic operation failed",
            Self::PayloadTooLarge => "password vault exceeds the 20 MiB size limit",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for PasswordVaultError {}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordVaultEntry {
    id: String,
    origin: String,
    title: String,
    username: String,
    password: String,
    created_at_unix_ms: u64,
    updated_at_unix_ms: u64,
}

impl Drop for PasswordVaultEntry {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordVaultPayload {
    entries: Vec<PasswordVaultEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PasswordVaultEntrySummary {
    pub id: String,
    pub origin: String,
    pub title: String,
    pub username: String,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

/// Password material returned by an explicit reveal/copy operation.
/// Its owned buffer is zeroized when dropped.
pub struct PasswordVaultPassword(String);

impl PasswordVaultPassword {
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn into_owned(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl Drop for PasswordVaultPassword {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// A parsed CSV credential. Its password is zeroized when dropped.
pub struct ImportedCredential {
    pub origin: String,
    pub title: String,
    pub username: String,
    password: String,
}

impl ImportedCredential {
    pub fn password(&self) -> &str {
        &self.password
    }
}

impl Drop for ImportedCredential {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VaultImportReport {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// Decrypted vault state. This type intentionally does not implement Debug.
pub struct PasswordVault {
    key: [u8; KEY_BYTES],
    salt: [u8; SALT_BYTES],
    entries: Vec<PasswordVaultEntry>,
}

impl Drop for PasswordVault {
    fn drop(&mut self) {
        self.key.zeroize();
        self.salt.zeroize();
        self.entries.clear();
    }
}

impl PasswordVault {
    /// Create a new, empty vault using a strong master password.
    pub fn create(master_password: &str) -> Result<Self, PasswordVaultError> {
        validate_master_password(master_password, true)?;
        let mut salt = [0u8; SALT_BYTES];
        OsRng.fill_bytes(&mut salt);
        let key = derive_key(master_password, &salt)?;
        Ok(Self {
            key,
            salt,
            entries: Vec::new(),
        })
    }

    /// Authenticate and decrypt an existing vault envelope.
    pub fn unlock(
        master_password: &str,
        envelope: &PasswordVaultEnvelope,
    ) -> Result<Self, PasswordVaultError> {
        validate_master_password(master_password, false)?;
        validate_envelope(envelope)?;

        let salt_bytes = decode_base64(&envelope.salt, SALT_BYTES)?;
        let iv = decode_base64(&envelope.iv, NONCE_BYTES)?;
        let tag = decode_base64(&envelope.tag, TAG_BYTES)?;
        let ciphertext = decode_base64_bounded(
            &envelope.ciphertext,
            MAX_PASSWORD_VAULT_BYTES,
        )?;
        let salt: [u8; SALT_BYTES] = salt_bytes
            .try_into()
            .map_err(|_| PasswordVaultError::CorruptEnvelope)?;
        let nonce: [u8; NONCE_BYTES] = iv
            .try_into()
            .map_err(|_| PasswordVaultError::CorruptEnvelope)?;
        let tag: [u8; TAG_BYTES] = tag
            .try_into()
            .map_err(|_| PasswordVaultError::CorruptEnvelope)?;

        let mut key = derive_key(master_password, &salt)?;
        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|_| PasswordVaultError::CryptoFailure)?;
        let mut authenticated_ciphertext = ciphertext;
        authenticated_ciphertext.extend_from_slice(&tag);
        let plaintext = cipher.decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: authenticated_ciphertext.as_ref(),
                aad: AAD,
            },
        );
        key.zeroize();
        let mut plaintext = plaintext
            .map_err(|_| PasswordVaultError::WrongPasswordOrCorruptData)?;
        let decoded = serde_json::from_slice::<PasswordVaultPayload>(&plaintext);
        plaintext.zeroize();
        let mut payload = decoded
            .map_err(|_| PasswordVaultError::WrongPasswordOrCorruptData)?;
        validate_entries(&mut payload.entries)
            .map_err(|_| PasswordVaultError::WrongPasswordOrCorruptData)?;

        Ok(Self {
            key: derive_key(master_password, &salt)?,
            salt,
            entries: payload.entries,
        })
    }

    /// Encrypt the in-memory vault into a portable JSON envelope.
    pub fn envelope(&self) -> Result<PasswordVaultEnvelope, PasswordVaultError> {
        let payload = PasswordVaultPayload {
            entries: self.entries.clone(),
        };
        let mut plaintext =
            serde_json::to_vec(&payload).map_err(|_| PasswordVaultError::CryptoFailure)?;
        if plaintext.len() > MAX_PASSWORD_VAULT_BYTES {
            plaintext.zeroize();
            return Err(PasswordVaultError::PayloadTooLarge);
        }

        let mut nonce = [0u8; NONCE_BYTES];
        OsRng.fill_bytes(&mut nonce);
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| PasswordVaultError::CryptoFailure)?;
        let encrypted = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext.as_ref(),
                    aad: AAD,
                },
            )
            .map_err(|_| PasswordVaultError::CryptoFailure)?;
        plaintext.zeroize();

        if encrypted.len() < TAG_BYTES {
            return Err(PasswordVaultError::CryptoFailure);
        }
        let split = encrypted.len() - TAG_BYTES;
        let (ciphertext, tag) = encrypted.split_at(split);
        Ok(PasswordVaultEnvelope {
            format: PASSWORD_VAULT_FORMAT.to_owned(),
            version: PASSWORD_VAULT_VERSION,
            kdf: "scrypt".to_owned(),
            kdf_params: PasswordVaultKdfParams::default(),
            salt: BASE64.encode(self.salt),
            iv: BASE64.encode(nonce),
            tag: BASE64.encode(tag),
            ciphertext: BASE64.encode(ciphertext),
        })
    }

    /// Change the master password without decrypting credentials to disk.
    pub fn change_master_password(
        &mut self,
        new_master_password: &str,
    ) -> Result<(), PasswordVaultError> {
        validate_master_password(new_master_password, true)?;
        let mut salt = [0u8; SALT_BYTES];
        OsRng.fill_bytes(&mut salt);
        let mut key = derive_key(new_master_password, &salt)?;
        self.key.zeroize();
        self.key.copy_from_slice(&key);
        key.zeroize();
        self.salt.copy_from_slice(&salt);
        salt.zeroize();
        Ok(())
    }

    /// Return password-free metadata for the manager list.
    pub fn entries(&self) -> Vec<PasswordVaultEntrySummary> {
        self.entries
            .iter()
            .map(|entry| PasswordVaultEntrySummary {
                id: entry.id.clone(),
                origin: entry.origin.clone(),
                title: entry.title.clone(),
                username: entry.username.clone(),
                created_at_unix_ms: entry.created_at_unix_ms,
                updated_at_unix_ms: entry.updated_at_unix_ms,
            })
            .collect()
    }

    /// Reveal one password. Callers must explicitly decide how to display or copy it.
    pub fn password(
        &self,
        id: &str,
    ) -> Result<PasswordVaultPassword, PasswordVaultError> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or(PasswordVaultError::EntryNotFound)?;
        Ok(PasswordVaultPassword(entry.password.clone()))
    }

    /// Save a new credential or update an existing origin/login pair.
    ///
    /// An omitted password on an update retains the existing secret. Supplying
    /// an ID which does not exist is an error rather than an accidental insert.
    pub fn upsert(
        &mut self,
        id: Option<&str>,
        origin: &str,
        title: &str,
        username: &str,
        password: Option<&str>,
    ) -> Result<String, PasswordVaultError> {
        let origin = normalize_origin(origin)?;
        let title = clean_text(title, 120);
        let username = clean_text(username, 254);
        if username.len() > 254
            || title.chars().count() > 120
            || password.is_some_and(|value| value.is_empty() || value.chars().count() > 4096)
        {
            return Err(PasswordVaultError::InvalidEntry);
        }

        let existing_index = if let Some(id) = id {
            if !valid_entry_id(id) {
                return Err(PasswordVaultError::InvalidEntryId);
            }
            Some(
                self.entries
                    .iter()
                    .position(|entry| entry.id == id)
                    .ok_or(PasswordVaultError::EntryNotFound)?,
            )
        } else {
            self.entries.iter().position(|entry| {
                entry.origin == origin
                    && entry.username.eq_ignore_ascii_case(&username)
            })
        };

        let now = now_unix_ms();
        if let Some(index) = existing_index {
            if let Some(password) = password {
                self.entries[index].password.zeroize();
                self.entries[index].password = password.to_owned();
            }
            self.entries[index].origin = origin;
            if !title.is_empty() {
                self.entries[index].title = title;
            }
            self.entries[index].username = username;
            self.entries[index].updated_at_unix_ms = now;
            return Ok(self.entries[index].id.clone());
        }

        let Some(password) = password else {
            return Err(PasswordVaultError::InvalidEntry);
        };
        if password.is_empty() || password.chars().count() > 4096 || username.is_empty() {
            return Err(PasswordVaultError::InvalidEntry);
        }
        if self.entries.len() >= MAX_PASSWORD_VAULT_ENTRIES {
            return Err(PasswordVaultError::EntryLimitReached);
        }
        let id = next_entry_id();
        self.entries.push(PasswordVaultEntry {
            id: id.clone(),
            title: if title.is_empty() {
                Url::parse(&origin)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_owned))
                    .unwrap_or_else(|| origin.clone())
            } else {
                title
            },
            origin,
            username,
            password: password.to_owned(),
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
        });
        Ok(id)
    }

    pub fn delete(&mut self, id: &str) -> Result<(), PasswordVaultError> {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return Err(PasswordVaultError::EntryNotFound);
        };
        self.entries.remove(index);
        Ok(())
    }

    /// Import common Chromium/Firefox CSV exports. Matching origin+username
    /// entries are updated; new credentials are appended. Invalid rows are skipped.
    pub fn import_csv(
        &mut self,
        csv: &str,
    ) -> Result<VaultImportReport, PasswordVaultError> {
        let imported = parse_password_csv(csv)?;
        let mut report = VaultImportReport::default();
        for entry in imported {
            let exists = self.entries.iter().any(|current| {
                current.origin == entry.origin
                    && current.username.eq_ignore_ascii_case(&entry.username)
            });
            match self.upsert(
                None,
                &entry.origin,
                &entry.title,
                &entry.username,
                Some(entry.password()),
            ) {
                Ok(_) if exists => report.updated += 1,
                Ok(_) => report.added += 1,
                Err(PasswordVaultError::EntryLimitReached) => {
                    report.skipped += 1;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(report)
    }

    /// Verify that the decrypted vault can be serialized before accepting it.
    pub fn validate(&self) -> Result<(), PasswordVaultError> {
        let mut entries = self.entries.clone();
        validate_entries(&mut entries)
    }
}

fn validate_master_password(
    value: &str,
    enforce_minimum: bool,
) -> Result<(), PasswordVaultError> {
    let count = value.chars().count();
    if value.is_empty() || value.len() > 1024 || count > 1024 {
        return Err(PasswordVaultError::MasterPasswordTooLong);
    }
    if enforce_minimum && count < 10 {
        return Err(PasswordVaultError::MasterPasswordTooShort);
    }
    Ok(())
}

fn derive_key(
    password: &str,
    salt: &[u8; SALT_BYTES],
) -> Result<[u8; KEY_BYTES], PasswordVaultError> {
    let params = Params::new(SCRYPT_LOG_N, SCRYPT_R, SCRYPT_P, KEY_BYTES)
        .map_err(|_| PasswordVaultError::CryptoFailure)?;
    let mut key = [0u8; KEY_BYTES];
    if scrypt(password.as_bytes(), salt, &params, &mut key).is_err() {
        key.zeroize();
        return Err(PasswordVaultError::CryptoFailure);
    }
    Ok(key)
}

fn validate_envelope(envelope: &PasswordVaultEnvelope) -> Result<(), PasswordVaultError> {
    if envelope.format != PASSWORD_VAULT_FORMAT
        || envelope.version != PASSWORD_VAULT_VERSION
        || envelope.kdf != "scrypt"
    {
        return Err(PasswordVaultError::UnsupportedFormat);
    }
    if envelope.kdf_params != PasswordVaultKdfParams::default() {
        return Err(PasswordVaultError::UnsupportedFormat);
    }
    if envelope.salt.len() > 32
        || envelope.iv.len() > 24
        || envelope.tag.len() > 24
        || envelope.ciphertext.len() > MAX_PASSWORD_VAULT_BYTES.div_ceil(3) * 4 + 8
    {
        return Err(PasswordVaultError::CorruptEnvelope);
    }
    let salt = decode_base64(&envelope.salt, SALT_BYTES)?;
    let iv = decode_base64(&envelope.iv, NONCE_BYTES)?;
    let tag = decode_base64(&envelope.tag, TAG_BYTES)?;
    let ciphertext = decode_base64_bounded(&envelope.ciphertext, MAX_PASSWORD_VAULT_BYTES)?;
    if salt.len() != SALT_BYTES
        || iv.len() != NONCE_BYTES
        || tag.len() != TAG_BYTES
        || ciphertext.is_empty()
    {
        return Err(PasswordVaultError::CorruptEnvelope);
    }
    Ok(())
}

fn decode_base64(value: &str, expected: usize) -> Result<Vec<u8>, PasswordVaultError> {
    let decoded = BASE64
        .decode(value)
        .map_err(|_| PasswordVaultError::CorruptEnvelope)?;
    if decoded.len() != expected {
        return Err(PasswordVaultError::CorruptEnvelope);
    }
    Ok(decoded)
}

fn decode_base64_bounded(
    value: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, PasswordVaultError> {
    if value.len() > max_bytes.div_ceil(3) * 4 + 8 {
        return Err(PasswordVaultError::CorruptEnvelope);
    }
    let decoded = BASE64
        .decode(value)
        .map_err(|_| PasswordVaultError::CorruptEnvelope)?;
    if decoded.is_empty() || decoded.len() > max_bytes {
        return Err(PasswordVaultError::CorruptEnvelope);
    }
    Ok(decoded)
}

pub fn normalize_origin(value: &str) -> Result<String, PasswordVaultError> {
    let value = value.trim();
    if value.is_empty() || value.len() > 2048 {
        return Err(PasswordVaultError::InvalidOrigin);
    }
    let candidate = if value.contains("://") {
        value.to_owned()
    } else {
        format!("https://{value}")
    };
    let parsed = Url::parse(&candidate).map_err(|_| PasswordVaultError::InvalidOrigin)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(PasswordVaultError::InvalidOrigin);
    }
    Ok(parsed.origin().ascii_serialization())
}

fn validate_entries(entries: &mut Vec<PasswordVaultEntry>) -> Result<(), PasswordVaultError> {
    if entries.len() > MAX_PASSWORD_VAULT_ENTRIES {
        return Err(PasswordVaultError::EntryLimitReached);
    }
    let mut ids = BTreeSet::new();
    for entry in entries {
        if !valid_entry_id(&entry.id) {
            return Err(PasswordVaultError::InvalidEntryId);
        }
        if !ids.insert(entry.id.clone()) {
            return Err(PasswordVaultError::DuplicateEntryId);
        }
        entry.origin = normalize_origin(&entry.origin)?;
        entry.title = clean_text(&entry.title, 120);
        entry.username = clean_text(&entry.username, 254);
        if entry.password.is_empty()
            || entry.password.chars().count() > 4096
            || entry.username.chars().count() > 254
            || entry.title.chars().count() > 120
        {
            return Err(PasswordVaultError::InvalidEntry);
        }
        if entry.title.is_empty() {
            entry.title = Url::parse(&entry.origin)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_else(|| entry.origin.clone());
        }
    }
    Ok(())
}

fn valid_entry_id(value: &str) -> bool {
    value.strip_prefix("vault_").is_some_and(|suffix| {
        suffix.len() == 24
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    })
}

fn next_entry_id() -> String {
    let mut bytes = [0u8; 12];
    OsRng.fill_bytes(&mut bytes);
    format!("vault_{}", bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
}

fn clean_text(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

/// Parse a CSV using RFC-4180 quoting rules and common browser export headers.
pub fn parse_password_csv(
    csv: &str,
) -> Result<Vec<ImportedCredential>, PasswordVaultError> {
    if csv.len() > MAX_PASSWORD_CSV_BYTES {
        return Err(PasswordVaultError::CsvTooLarge);
    }
    let rows = parse_csv_rows(csv)?;
    if rows.len() < 2 {
        return Err(PasswordVaultError::CsvNoCredentials);
    }
    let headers = rows[0]
        .iter()
        .map(|value| {
            value
                .trim()
                .to_lowercase()
                .chars()
                .filter(|character| !character.is_whitespace() && !matches!(character, '_' | '-'))
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    let find_column = |names: &[&str]| headers.iter().position(|value| names.contains(&value.as_str()));
    let url_column = find_column(&["url", "website", "websiteurl", "site", "адрес", "сайт"]);
    let username_column = find_column(&["username", "user", "login", "логин", "имяпользователя"]);
    let password_column = find_column(&["password", "пароль"]);
    let title_column = find_column(&["name", "title", "sitename", "название"]);
    let (Some(url_column), Some(password_column)) = (url_column, password_column) else {
        return Err(PasswordVaultError::CsvMissingColumns);
    };

    let mut imported = Vec::new();
    for row in rows.iter().skip(1) {
        let password = row.get(password_column).map(|value| value.as_str()).unwrap_or_default();
        if password.is_empty() || password.chars().count() > 4096 {
            continue;
        }
        let raw_origin = row.get(url_column).map(|value| value.as_str()).unwrap_or_default();
        let Ok(origin) = normalize_origin(raw_origin) else {
            continue;
        };
        let username = username_column
            .and_then(|index| row.get(index))
            .map(|value| value.as_str().to_owned())
            .unwrap_or_default();
        if username.chars().count() > 254 {
            continue;
        }
        let title = title_column
            .and_then(|index| row.get(index))
            .map(|value| clean_text(value, 120))
            .unwrap_or_default();
        imported.push(ImportedCredential {
            origin,
            title,
            username,
            password: password.to_owned(),
        });
        if imported.len() > MAX_PASSWORD_VAULT_ENTRIES {
            return Err(PasswordVaultError::CsvTooManyRows);
        }
    }
    if imported.is_empty() {
        return Err(PasswordVaultError::CsvNoCredentials);
    }
    Ok(imported)
}

fn parse_csv_rows(csv: &str) -> Result<Vec<Vec<Zeroizing<String>>>, PasswordVaultError> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = Zeroizing::new(String::new());
    let mut quoted = false;
    let mut after_quote = false;
    let source = csv.strip_prefix('\u{feff}').unwrap_or(csv);
    let mut chars = source.chars().peekable();

    while let Some(character) = chars.next() {
        if quoted {
            match character {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => {
                    quoted = false;
                    after_quote = true;
                }
                _ => cell.push(character),
            }
            continue;
        }

        if after_quote {
            match character {
                ',' => {
                    row.push(Zeroizing::new(std::mem::take(&mut *cell)));
                    after_quote = false;
                }
                '\n' | '\r' => {
                    if character == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(Zeroizing::new(std::mem::take(&mut *cell)));
                    if row.iter().any(|value| !value.is_empty()) {
                        rows.push(std::mem::take(&mut row));
                        if rows.len() > MAX_PASSWORD_VAULT_ENTRIES + 1 {
                            return Err(PasswordVaultError::CsvTooManyRows);
                        }
                    } else {
                        row.clear();
                    }
                    after_quote = false;
                }
                value if value.is_whitespace() => {}
                _ => return Err(PasswordVaultError::CsvMalformed),
            }
            continue;
        }

        match character {
            '"' if cell.is_empty() => quoted = true,
            '"' => return Err(PasswordVaultError::CsvMalformed),
            ',' => row.push(Zeroizing::new(std::mem::take(&mut *cell))),
            '\n' | '\r' => {
                if character == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(Zeroizing::new(std::mem::take(&mut *cell)));
                if row.iter().any(|value| !value.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                    if rows.len() > MAX_PASSWORD_VAULT_ENTRIES + 1 {
                        return Err(PasswordVaultError::CsvTooManyRows);
                    }
                } else {
                    row.clear();
                }
            }
            _ => cell.push(character),
        }
    }

    if quoted {
        return Err(PasswordVaultError::CsvMalformed);
    }
    if !cell.is_empty() || !row.is_empty() || after_quote {
        row.push(Zeroizing::new(std::mem::take(&mut *cell)));
        if row.iter().any(|value| !value.is_empty()) {
            rows.push(row);
        }
    }
    if rows.len() > MAX_PASSWORD_VAULT_ENTRIES + 1 {
        return Err(PasswordVaultError::CsvTooManyRows);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_vault_encrypts_and_unlocks_without_plaintext_in_the_envelope() {
        let mut vault = PasswordVault::create("a-long-master-password").unwrap();
        vault
            .upsert(
                None,
                "https://example.com/login?next=1",
                "Example",
                "alice",
                Some("correct horse battery staple"),
            )
            .unwrap();
        let envelope = vault.envelope().unwrap();
        let serialized = serde_json::to_string(&envelope).unwrap();
        assert!(!serialized.contains("correct horse battery staple"));
        assert!(!serialized.contains("alice"));

        let unlocked = PasswordVault::unlock("a-long-master-password", &envelope).unwrap();
        assert_eq!(unlocked.entries().len(), 1);
        assert_eq!(unlocked.entries()[0].origin, "https://example.com");
        assert_eq!(
            unlocked.password(&unlocked.entries()[0].id).unwrap().expose(),
            "correct horse battery staple"
        );
    }

    #[test]
    fn wrong_password_and_modified_ciphertext_are_rejected() {
        let vault = PasswordVault::create("a-long-master-password").unwrap();
        let envelope = vault.envelope().unwrap();
        assert_eq!(
            PasswordVault::unlock("a-different-master-password", &envelope)
                .err(),
            Some(PasswordVaultError::WrongPasswordOrCorruptData)
        );
        let mut modified = envelope;
        let mut bytes = BASE64.decode(&modified.ciphertext).unwrap();
        bytes[0] ^= 0x80;
        modified.ciphertext = BASE64.encode(bytes);
        assert_eq!(
            PasswordVault::unlock("a-long-master-password", &modified).err(),
            Some(PasswordVaultError::WrongPasswordOrCorruptData)
        );
    }

    #[test]
    fn master_password_change_invalidates_the_old_password() {
        let mut vault = PasswordVault::create("old-master-password").unwrap();
        vault
            .upsert(None, "example.com", "Example", "alice", Some("secret"))
            .unwrap();
        vault.change_master_password("new-master-password").unwrap();
        let envelope = vault.envelope().unwrap();
        assert_eq!(
            PasswordVault::unlock("old-master-password", &envelope).err(),
            Some(PasswordVaultError::WrongPasswordOrCorruptData)
        );
        assert!(PasswordVault::unlock("new-master-password", &envelope).is_ok());
    }

    #[test]
    fn credential_updates_preserve_unchanged_password_and_delete_by_id() {
        let mut vault = PasswordVault::create("a-long-master-password").unwrap();
        let id = vault
            .upsert(None, "example.com", "Example", "alice", Some("one"))
            .unwrap();
        let updated = vault
            .upsert(Some(&id), "https://example.com/path", "Work", "alice", None)
            .unwrap();
        assert_eq!(id, updated);
        assert_eq!(vault.password(&id).unwrap().expose(), "one");
        assert_eq!(vault.entries()[0].title, "Work");
        vault.delete(&id).unwrap();
        assert_eq!(vault.entries().len(), 0);
        assert_eq!(vault.delete(&id), Err(PasswordVaultError::EntryNotFound));
    }

    #[test]
    fn csv_import_handles_quoted_commas_and_updates_duplicate_accounts() {
        let mut vault = PasswordVault::create("a-long-master-password").unwrap();
        let first = vault.import_csv(
            "name,url,username,password\n\"Example, Inc\",https://example.com/login,alice,one\n",
        ).unwrap();
        assert_eq!(first.added, 1);
        assert_eq!(first.updated, 0);
        let second = vault.import_csv(
            "name,url,username,password\nExample,https://example.com/other,alice,two\n",
        ).unwrap();
        assert_eq!(second.updated, 1);
        assert_eq!(vault.entries().len(), 1);
        assert_eq!(vault.password(&vault.entries()[0].id).unwrap().expose(), "two");
    }

    #[test]
    fn csv_parser_accepts_chromium_headers_and_skips_unsafe_rows() {
        let rows = parse_password_csv(
            "\u{feff}name,url,username,password\nExample,https://example.com,alice,secret\nBad,javascript:alert(1),bob,nope\n",
        ).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].origin, "https://example.com");
        assert_eq!(rows[0].username, "alice");
    }

    #[test]
    fn origin_normalization_rejects_non_web_schemes_and_url_credentials() {
        assert_eq!(
            normalize_origin("example.com/path").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            normalize_origin("http://localhost:3000/login").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(
            normalize_origin("javascript:alert(1)"),
            Err(PasswordVaultError::InvalidOrigin)
        );
        assert_eq!(
            normalize_origin("https://user:pass@example.com"),
            Err(PasswordVaultError::InvalidOrigin)
        );
    }

    #[test]
    fn malformed_csv_quotes_and_oversized_rows_are_rejected() {
        assert!(matches!(
            parse_password_csv("url,password\nhttps://example.com,\"unterminated\n"),
            Err(PasswordVaultError::CsvMalformed)
        ));
        let csv = format!("url,password\n{}", "x".repeat(MAX_PASSWORD_CSV_BYTES + 1));
        assert!(matches!(
            parse_password_csv(&csv),
            Err(PasswordVaultError::CsvTooLarge)
        ));
    }

    #[test]
    fn envelope_validation_rejects_unsupported_kdf_parameters() {
        let vault = PasswordVault::create("a-long-master-password").unwrap();
        let mut envelope = vault.envelope().unwrap();
        envelope.kdf_params.n = 1 << 20;
        assert_eq!(
            PasswordVault::unlock("a-long-master-password", &envelope).err(),
            Some(PasswordVaultError::UnsupportedFormat)
        );
    }
}
