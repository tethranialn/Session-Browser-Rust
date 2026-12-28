//! Versioned backup package validation and password-based authenticated encryption.
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use rand::{rngs::OsRng, RngCore};
use scrypt::{scrypt, Params};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

pub const BACKUP_SCHEMA_VERSION: u32 = 1;
pub const MAX_PROFILE_FILE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_BACKUP_BYTES: usize = 512 * 1024 * 1024;
const MAGIC: &[u8; 6] = b"PSBR01";
const SALT_BYTES: usize = 16;
const NONCE_BYTES: usize = 12;
const KDF_LOG_N: u8 = 15;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileFile {
    pub partition_name: String,
    pub relative_path: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupManifest {
    pub schema_version: u32,
    pub created_at_unix_ms: u64,
    pub includes_profiles: bool,
    pub includes_accounts: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupPackage {
    pub manifest: BackupManifest,
    pub state_json: Vec<u8>,
    #[serde(default)]
    pub accounts_json: Option<Vec<u8>>,
    #[serde(default)]
    pub profile_files: Vec<ProfileFile>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackupError {
    InvalidFormat,
    UnsupportedVersion,
    InvalidPassword,
    InvalidPath,
    InvalidPartition,
    FileTooLarge,
    ArchiveTooLarge,
    CryptoFailure,
    InvalidPayload,
}

impl BackupPackage {
    pub fn validate(&self) -> Result<(), BackupError> {
        if self.manifest.schema_version != BACKUP_SCHEMA_VERSION {
            return Err(BackupError::UnsupportedVersion);
        }
        if self.state_json.is_empty() || self.state_json.len() > 32 * 1024 * 1024 {
            return Err(BackupError::InvalidPayload);
        }
        if self
            .accounts_json
            .as_ref()
            .is_some_and(|data| data.len() > 32 * 1024 * 1024)
        {
            return Err(BackupError::ArchiveTooLarge);
        }
        if !self.manifest.includes_accounts && self.accounts_json.is_some() {
            return Err(BackupError::InvalidPayload);
        }
        if !self.manifest.includes_profiles && !self.profile_files.is_empty() {
            return Err(BackupError::InvalidPayload);
        }

        let mut total = self.state_json.len() + self.accounts_json.as_ref().map_or(0, Vec::len);
        let mut paths = std::collections::BTreeSet::new();
        for file in &self.profile_files {
            if !valid_partition_name(&file.partition_name) {
                return Err(BackupError::InvalidPartition);
            }
            if !is_safe_relative_path(&file.relative_path) {
                return Err(BackupError::InvalidPath);
            }
            if file.data.len() > MAX_PROFILE_FILE_BYTES {
                return Err(BackupError::FileTooLarge);
            }
            if !paths.insert((file.partition_name.as_str(), file.relative_path.as_str())) {
                return Err(BackupError::InvalidPath);
            }
            total = total
                .checked_add(file.data.len())
                .ok_or(BackupError::ArchiveTooLarge)?;
            if total > MAX_BACKUP_BYTES {
                return Err(BackupError::ArchiveTooLarge);
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<Vec<u8>, BackupError> {
        self.validate()?;
        serde_json::to_vec(self).map_err(|_| BackupError::InvalidPayload)
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, BackupError> {
        if bytes.len() > MAX_BACKUP_BYTES {
            return Err(BackupError::ArchiveTooLarge);
        }
        let package: Self =
            serde_json::from_slice(bytes).map_err(|_| BackupError::InvalidFormat)?;
        package.validate()?;
        Ok(package)
    }
}

pub fn is_safe_relative_path(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 1024
        || value.contains('\0')
        || value.contains('\\')
        || value.starts_with('/')
        || value.starts_with('~')
        || value.contains(':')
    {
        return false;
    }
    if value
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return false;
    }
    Path::new(value)
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
}

fn valid_partition_name(value: &str) -> bool {
    ["psb_tab_", "psb_group_"].iter().any(|prefix| {
        value.strip_prefix(prefix).is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
    })
}

/// Encrypt bytes using scrypt-derived AES-256-GCM. The envelope contains the
/// format marker, random salt, nonce and authenticated ciphertext.
pub fn encrypt_backup(plaintext: &[u8], password: &str) -> Result<Vec<u8>, BackupError> {
    if password.len() < 8 || password.len() > 1024 {
        return Err(BackupError::InvalidPassword);
    }
    if plaintext.len() > MAX_BACKUP_BYTES {
        return Err(BackupError::ArchiveTooLarge);
    }
    let mut salt = [0u8; SALT_BYTES];
    let mut nonce = [0u8; NONCE_BYTES];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce);
    let params = Params::new(KDF_LOG_N, 8, 1, 32).map_err(|_| BackupError::CryptoFailure)?;
    let mut key = [0u8; 32];
    scrypt(password.as_bytes(), &salt, &params, &mut key)
        .map_err(|_| BackupError::CryptoFailure)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| BackupError::CryptoFailure)?;
    let encrypted = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext)
        .map_err(|_| BackupError::CryptoFailure)?;
    key.fill(0);

    let mut envelope = Vec::with_capacity(MAGIC.len() + SALT_BYTES + NONCE_BYTES + encrypted.len());
    envelope.extend_from_slice(MAGIC);
    envelope.extend_from_slice(&salt);
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&encrypted);
    Ok(envelope)
}

pub fn decrypt_backup(envelope: &[u8], password: &str) -> Result<Vec<u8>, BackupError> {
    let header = MAGIC.len() + SALT_BYTES + NONCE_BYTES;
    if envelope.len() < header + 16
        || envelope.len() > MAX_BACKUP_BYTES + header + 16
        || !envelope.starts_with(MAGIC)
    {
        return Err(BackupError::InvalidFormat);
    }
    if password.len() < 8 || password.len() > 1024 {
        return Err(BackupError::InvalidPassword);
    }
    let salt = &envelope[MAGIC.len()..MAGIC.len() + SALT_BYTES];
    let nonce = &envelope[MAGIC.len() + SALT_BYTES..header];
    let ciphertext = &envelope[header..];
    let params = Params::new(KDF_LOG_N, 8, 1, 32).map_err(|_| BackupError::CryptoFailure)?;
    let mut key = [0u8; 32];
    scrypt(password.as_bytes(), salt, &params, &mut key).map_err(|_| BackupError::CryptoFailure)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| BackupError::CryptoFailure)?;
    let plaintext = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| BackupError::InvalidPassword)?;
    key.fill(0);
    if plaintext.len() > MAX_BACKUP_BYTES {
        return Err(BackupError::ArchiveTooLarge);
    }
    Ok(plaintext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_validation_blocks_traversal_absolute_and_windows_paths() {
        assert!(is_safe_relative_path("Network/Cookies"));
        assert!(is_safe_relative_path("Local Storage/leveldb/000001.log"));
        assert!(!is_safe_relative_path("../outside"));
        assert!(!is_safe_relative_path("/etc/passwd"));
        assert!(!is_safe_relative_path("C:/Windows/win.ini"));
        assert!(!is_safe_relative_path("..\\outside"));
        assert!(!is_safe_relative_path("folder//file"));
    }

    #[test]
    fn profile_backup_rejects_anonymous_and_invalid_partition_names() {
        let package = BackupPackage {
            manifest: BackupManifest {
                schema_version: 1,
                created_at_unix_ms: 1,
                includes_profiles: true,
                includes_accounts: false,
            },
            state_json: b"{}".to_vec(),
            accounts_json: None,
            profile_files: vec![ProfileFile {
                partition_name: "psb_anon_tab_secret".into(),
                relative_path: "Cookies".into(),
                data: vec![1],
            }],
        };
        assert_eq!(package.validate(), Err(BackupError::InvalidPartition));
    }

    #[test]
    fn password_envelope_round_trips_and_rejects_wrong_password_or_modified_data() {
        let encrypted = encrypt_backup(b"session backup", "long-passphrase").unwrap();
        assert!(encrypted.starts_with(MAGIC));
        assert_eq!(
            decrypt_backup(&encrypted, "long-passphrase").unwrap(),
            b"session backup"
        );
        assert_eq!(
            decrypt_backup(&encrypted, "wrong-password"),
            Err(BackupError::InvalidPassword)
        );
        let mut modified = encrypted;
        let last = modified.len() - 1;
        modified[last] ^= 0x40;
        assert_eq!(
            decrypt_backup(&modified, "long-passphrase"),
            Err(BackupError::InvalidPassword)
        );
    }

    #[test]
    fn package_round_trip_validates_sections_and_paths() {
        let package = BackupPackage {
            manifest: BackupManifest {
                schema_version: 1,
                created_at_unix_ms: 10,
                includes_profiles: true,
                includes_accounts: true,
            },
            state_json: b"{\"schema_version\":1}".to_vec(),
            accounts_json: Some(b"[]".to_vec()),
            profile_files: vec![ProfileFile {
                partition_name: "psb_group_main".into(),
                relative_path: "Cookies".into(),
                data: vec![1, 2, 3],
            }],
        };
        let json = package.to_json().unwrap();
        assert_eq!(BackupPackage::from_json(&json).unwrap(), package);
    }
}
