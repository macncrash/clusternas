use crate::config::ClusterConfig;
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, Context, Result};
use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupFormat {
    RedactedJson,
    EncryptedFull,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupMetadata {
    pub schema_version: u32,
    pub node_name: String,
    pub created_at: DateTime<Utc>,
    pub format: BackupFormat,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupBundle {
    pub metadata: BackupMetadata,
    /// Present when format == RedactedJson
    pub config: Option<ClusterConfig>,
    /// Present when format == EncryptedFull (AES-256-GCM ciphertext of JSON ClusterConfig)
    pub salt_b64: Option<String>,
    pub nonce_b64: Option<String>,
    pub ciphertext_b64: Option<String>,
}

impl BackupBundle {
    pub fn export_redacted(cfg: &ClusterConfig) -> Result<Self> {
        let sanitized = cfg.redacted();
        let json = serde_json::to_vec(&sanitized)?;
        let sha256 = hex::encode(Sha256::digest(&json));
        Ok(Self {
            metadata: BackupMetadata {
                schema_version: cfg.schema_version,
                node_name: cfg.node_name.clone(),
                created_at: Utc::now(),
                format: BackupFormat::RedactedJson,
                sha256,
            },
            config: Some(sanitized),
            salt_b64: None,
            nonce_b64: None,
            ciphertext_b64: None,
        })
    }

    pub fn export_encrypted(cfg: &ClusterConfig, passphrase: &str) -> Result<Self> {
        if passphrase.len() < 8 {
            return Err(anyhow!("Backup passphrase must be at least 8 characters"));
        }
        let plaintext = serde_json::to_vec(cfg)?;
        let sha256 = hex::encode(Sha256::digest(&plaintext));

        let mut salt = [0u8; 16];
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut salt);
        rand::thread_rng().fill_bytes(&mut nonce_bytes);

        let mut key = [0u8; 32];
        Argon2::default()
            .hash_password_into(passphrase.as_bytes(), &salt, &mut key)
            .map_err(|e| anyhow!("Argon2 KDF failed: {e}"))?;

        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|e| anyhow!("AES-256-GCM init failed: {e}"))?;
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_ref())
            .map_err(|e| anyhow!("AES-256-GCM encryption failed: {e}"))?;

        Ok(Self {
            metadata: BackupMetadata {
                schema_version: cfg.schema_version,
                node_name: cfg.node_name.clone(),
                created_at: Utc::now(),
                format: BackupFormat::EncryptedFull,
                sha256,
            },
            config: None,
            salt_b64: Some(B64.encode(salt)),
            nonce_b64: Some(B64.encode(nonce_bytes)),
            ciphertext_b64: Some(B64.encode(ciphertext)),
        })
    }

    pub fn restore(&self, passphrase: Option<&str>) -> Result<ClusterConfig> {
        match self.metadata.format {
            BackupFormat::RedactedJson => self
                .config
                .clone()
                .ok_or_else(|| anyhow!("Redacted backup bundle is missing config payload")),
            BackupFormat::EncryptedFull => {
                let pass = passphrase.ok_or_else(|| {
                    anyhow!("Passphrase is required to decrypt full backup bundle")
                })?;
                let salt = B64
                    .decode(
                        self.salt_b64
                            .as_deref()
                            .ok_or_else(|| anyhow!("Missing salt"))?,
                    )
                    .context("invalid salt base64")?;
                let nonce_bytes = B64
                    .decode(
                        self.nonce_b64
                            .as_deref()
                            .ok_or_else(|| anyhow!("Missing nonce"))?,
                    )
                    .context("invalid nonce base64")?;
                let ciphertext = B64
                    .decode(
                        self.ciphertext_b64
                            .as_deref()
                            .ok_or_else(|| anyhow!("Missing ciphertext"))?,
                    )
                    .context("invalid ciphertext base64")?;

                let mut key = [0u8; 32];
                Argon2::default()
                    .hash_password_into(pass.as_bytes(), &salt, &mut key)
                    .map_err(|e| anyhow!("Argon2 KDF failed: {e}"))?;

                let cipher = Aes256Gcm::new_from_slice(&key)
                    .map_err(|e| anyhow!("AES-256-GCM init failed: {e}"))?;
                let plaintext = cipher
                    .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_ref())
                    .map_err(|_| anyhow!("Decryption failed: invalid passphrase or corrupted backup"))?;

                let actual_sha = hex::encode(Sha256::digest(&plaintext));
                if actual_sha != self.metadata.sha256 {
                    return Err(anyhow!("Backup integrity check (SHA-256) failed"));
                }

                let cfg: ClusterConfig =
                    serde_json::from_slice(&plaintext).context("invalid JSON config payload")?;
                Ok(cfg)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_backup_roundtrip() {
        let mut cfg = ClusterConfig::default();
        cfg.node_name = "vault-test".into();
        cfg.rustfs.secret_key = "super-secret-value".into();

        let bundle = BackupBundle::export_encrypted(&cfg, "correct-horse-battery").unwrap();
        assert!(bundle.config.is_none());

        let restored = bundle.restore(Some("correct-horse-battery")).unwrap();
        assert_eq!(restored.node_name, "vault-test");
        assert_eq!(restored.rustfs.secret_key, "super-secret-value");

        assert!(bundle.restore(Some("wrong-passphrase")).is_err());
    }

    #[test]
    fn redacted_backup_strips_secrets() {
        let mut cfg = ClusterConfig::default();
        cfg.rustfs.secret_key = "do-not-leak".into();
        let bundle = BackupBundle::export_redacted(&cfg).unwrap();
        let restored = bundle.restore(None).unwrap();
        assert_eq!(restored.rustfs.secret_key, "<REDACTED>");
    }
}
