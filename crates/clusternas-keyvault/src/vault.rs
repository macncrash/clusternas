use crate::boot_geli::{self, BootMigrationPlan};
use crate::crypto::{
    aes_gcm_unwrap, aes_gcm_wrap, combine_usb_and_tpm_shares, constant_time_eq,
    decrypt_recovery_kit, encrypt_recovery_kit, generate_random_key, key_fingerprint,
    unwrap_with_passphrase, wrap_with_passphrase, PassphraseWrappedKey, RecoveryKitPayload,
    RecoveryVolumeEntry, VMK_LEN, VOLUME_KEY_LEN,
};
use crate::tpm2::{
    ensure_private_dir, is_tpm2_present, seal_secret_to_tpm2, set_mode, tpm2_device_path,
    unseal_secret_from_tpm2,
};
use crate::usb::{
    is_usb_token_attached, provision_usb_token, read_usb_token_key, validate_removable_usb_device,
};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use clusternas_core::{
    BootGeliStatus, EnrolledVolumeKey, HardwareTokenStatus, KeyVaultConfig, UsbTokenDevice,
    VaultBackend,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tracing::{info, warn};
use uuid::Uuid;
use zeroize::Zeroizing;

const VAULT_FILENAME: &str = "vault.json";
const TPM_PUB_FILENAME: &str = "vmk.pub";
const TPM_PRIV_FILENAME: &str = "vmk.priv";
const RECOVERY_VMK_AAD_PREFIX: &str = "clusternas-recovery-vmk-v1:";
const VOLUME_KEY_AAD_PREFIX: &str = "clusternas-volume-key-v1:";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultStore {
    pub schema_version: u32,
    pub vault_id: String,
    pub backend: VaultBackend,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub tpm2_sealed: bool,
    pub tpm2_pub_file: Option<String>,
    pub tpm2_priv_file: Option<String>,
    pub usb_token_label: Option<String>,
    pub usb_device_hint: Option<String>,
    pub usb_key_fingerprint: Option<String>,
    pub vmk_fingerprint: Option<String>,
    pub recovery_wrapped_vmk: Option<PassphraseWrappedKey>,
    pub volumes: BTreeMap<String, WrappedVolumeKey>,
}

impl Default for VaultStore {
    fn default() -> Self {
        let now = Utc::now();
        Self {
            schema_version: 1,
            vault_id: Uuid::new_v4().to_string(),
            backend: VaultBackend::Uninitialized,
            created_at: now,
            updated_at: now,
            tpm2_sealed: false,
            tpm2_pub_file: None,
            tpm2_priv_file: None,
            usb_token_label: None,
            usb_device_hint: None,
            usb_key_fingerprint: None,
            vmk_fingerprint: None,
            recovery_wrapped_vmk: None,
            volumes: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrappedVolumeKey {
    pub target: String,
    pub kind: String,
    pub key_id: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
    pub key_sha256: String,
    pub enrolled_at: DateTime<Utc>,
    pub rotated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEnrollmentReceipt {
    pub vault_id: String,
    pub backend: VaultBackend,
    pub recovery_key_hex: String,
    pub vmk_fingerprint: String,
    pub tpm2_sealed: bool,
    pub usb_device: Option<String>,
    pub usb_label: Option<String>,
    pub recovery_passphrase_configured: bool,
    pub enrolled_at: DateTime<Utc>,
    pub notes: String,
}

#[derive(Clone)]
pub struct KeyVaultManager {
    config: KeyVaultConfig,
    /// In-memory VMK cache used only for `SoftwarePassphrase` or explicit passphrase unlock.
    /// Automatically zeroized on drop / lock. Never persisted in plaintext.
    unlocked_vmk: Arc<RwLock<Option<Zeroizing<Vec<u8>>>>>,
}

impl std::fmt::Debug for KeyVaultManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let unlocked = self
            .unlocked_vmk
            .read()
            .map(|g| g.is_some())
            .unwrap_or(false);
        f.debug_struct("KeyVaultManager")
            .field("config", &self.config)
            .field("in_memory_unlocked", &unlocked)
            .finish()
    }
}

impl KeyVaultManager {
    pub fn new(config: KeyVaultConfig) -> Self {
        Self {
            config,
            unlocked_vmk: Arc::new(RwLock::new(None)),
        }
    }

    pub fn config(&self) -> &KeyVaultConfig {
        &self.config
    }

    pub fn vault_path(&self) -> PathBuf {
        self.config.vault_dir.join(VAULT_FILENAME)
    }

    /// Returns true if `/dev/tpm0` is present on this host.
    pub fn is_tpm2_present() -> bool {
        is_tpm2_present()
    }

    fn load_store(&self) -> Result<VaultStore> {
        let path = self.vault_path();
        if !path.exists() {
            return Ok(VaultStore::default());
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("reading keyvault store {}", path.display()))?;
        let store: VaultStore = serde_json::from_str(&raw)
            .with_context(|| format!("parsing keyvault store {}", path.display()))?;
        Ok(store)
    }

    fn save_store(&self, store: &VaultStore) -> Result<()> {
        ensure_private_dir(&self.config.vault_dir)?;
        let path = self.vault_path();
        let tmp = self.config.vault_dir.join(format!(
            ".vault.json.tmp.{}",
            Uuid::new_v4().simple()
        ));

        let serialized = serde_json::to_vec_pretty(store)?;
        std::fs::write(&tmp, serialized)
            .with_context(|| format!("writing temp keyvault store {}", tmp.display()))?;
        set_mode(&tmp, 0o600)?;
        std::fs::rename(&tmp, &path)
            .with_context(|| format!("replacing keyvault store {}", path.display()))?;
        set_mode(&path, 0o600)?;
        Ok(())
    }

    fn verify_vmk_fingerprint(store: &VaultStore, vmk: &[u8]) -> Result<()> {
        if vmk.len() != VMK_LEN {
            return Err(anyhow!(
                "Unsealed VMK has unexpected length {} (expected {})",
                vmk.len(),
                VMK_LEN
            ));
        }
        if let Some(expected) = store.vmk_fingerprint.as_deref() {
            let actual = key_fingerprint(vmk);
            if !constant_time_eq(actual.as_bytes(), expected.as_bytes()) {
                return Err(anyhow!(
                    "Unsealed VMK fingerprint mismatch (hardware token or TPM object does not match this vault)"
                ));
            }
        }
        Ok(())
    }

    /// Re-encrypt all existing volume keys from `old_vmk` to `new_vmk` when migrating backends.
    fn rewrap_existing_volumes(
        store: &mut VaultStore,
        old_vmk: &[u8],
        new_vmk: &[u8],
    ) -> Result<()> {
        for (target, entry) in store.volumes.iter_mut() {
            let aad = format!("{VOLUME_KEY_AAD_PREFIX}{target}");
            let raw = aes_gcm_unwrap(old_vmk, aad.as_bytes(), &entry.nonce_b64, &entry.ciphertext_b64)
                .with_context(|| format!("unwrapping volume key for '{target}' during migration"))?;
            let (nonce_b64, ciphertext_b64) = aes_gcm_wrap(new_vmk, aad.as_bytes(), &raw)?;
            entry.nonce_b64 = nonce_b64;
            entry.ciphertext_b64 = ciphertext_b64;
        }
        Ok(())
    }

    /// Enroll hardware TPM 2.0 sealing (`/dev/tpm0`) without a recovery passphrase.
    /// Returns a one-time offline recovery key (hex).
    pub fn enroll_tpm2(&self) -> Result<VaultEnrollmentReceipt> {
        self.enroll_tpm2_with_recovery(None)
    }

    /// Enroll hardware TPM 2.0 sealing (`/dev/tpm0`), optionally storing an Argon2+AES-GCM
    /// recovery-passphrase-wrapped copy of the VMK in `vault.json`.
    pub fn enroll_tpm2_with_recovery(
        &self,
        recovery_passphrase: Option<&str>,
    ) -> Result<VaultEnrollmentReceipt> {
        if !Self::is_tpm2_present() {
            return Err(anyhow!(
                "TPM 2.0 device (/dev/tpm0) is not available on this host"
            ));
        }

        let mut store = self.load_store()?;
        let old_vmk = if store.backend != VaultBackend::Uninitialized && !store.volumes.is_empty() {
            self.unseal_vmk().ok()
        } else {
            None
        };

        let vmk = generate_random_key(VMK_LEN);
        let vmk_fp = key_fingerprint(&vmk);

        seal_secret_to_tpm2(
            &self.config.vault_dir,
            &vmk,
            TPM_PUB_FILENAME,
            TPM_PRIV_FILENAME,
        )?;

        if let Some(prev) = old_vmk.as_ref() {
            Self::rewrap_existing_volumes(&mut store, prev, &vmk)?;
        }

        let recovery_wrapped = match recovery_passphrase {
            Some(pass) if !pass.is_empty() => {
                let aad = format!("{RECOVERY_VMK_AAD_PREFIX}{}", store.vault_id);
                Some(wrap_with_passphrase(pass, aad.as_bytes(), &vmk)?)
            }
            _ => None,
        };

        let now = Utc::now();
        store.backend = VaultBackend::Tpm2Hardware;
        store.tpm2_sealed = true;
        store.tpm2_pub_file = Some(TPM_PUB_FILENAME.to_string());
        store.tpm2_priv_file = Some(TPM_PRIV_FILENAME.to_string());
        store.vmk_fingerprint = Some(vmk_fp.clone());
        store.recovery_wrapped_vmk = recovery_wrapped;
        store.updated_at = now;

        self.save_store(&store)?;

        info!(vault_id = %store.vault_id, "enrolled TPM 2.0 hardware vault");

        Ok(VaultEnrollmentReceipt {
            vault_id: store.vault_id,
            backend: VaultBackend::Tpm2Hardware,
            recovery_key_hex: hex::encode(vmk.as_slice()),
            vmk_fingerprint: vmk_fp,
            tpm2_sealed: true,
            usb_device: None,
            usb_label: None,
            recovery_passphrase_configured: store.recovery_wrapped_vmk.is_some(),
            enrolled_at: now,
            notes: "Store this one-time offline recovery key securely; it will not be shown again."
                .to_string(),
        })
    }

    /// Enroll a removable USB hardware token (`da[0-9]+`, NEVER `nda*`/`ada*`).
    /// Partitions with GPT + UFS (`CLUSTERNAS_KEY`), writes `vmk.key` (`0400`), unmounts,
    /// and optionally combines the USB key share with a TPM 2.0 sealed share (`UsbPlusTpm2`).
    pub fn enroll_usb_token(
        &self,
        block_device: &str,
        recovery_passphrase: &str,
        combine_with_tpm2: bool,
    ) -> Result<VaultEnrollmentReceipt> {
        let dev = validate_removable_usb_device(block_device)?;

        if combine_with_tpm2 && !Self::is_tpm2_present() {
            return Err(anyhow!(
                "Cannot enroll UsbPlusTpm2 backend: hardware TPM 2.0 (/dev/tpm0) is not present"
            ));
        }
        if !recovery_passphrase.is_empty() && recovery_passphrase.len() < 8 {
            return Err(anyhow!(
                "Recovery passphrase must be at least 8 characters (or leave empty to omit)"
            ));
        }

        let mut store = self.load_store()?;
        let old_vmk = if store.backend != VaultBackend::Uninitialized && !store.volumes.is_empty() {
            self.unseal_vmk().ok()
        } else {
            None
        };

        let usb_share = generate_random_key(VMK_LEN);
        let (vmk, backend, tpm2_sealed) = if combine_with_tpm2 {
            let tpm_share = generate_random_key(VMK_LEN);
            let combined = combine_usb_and_tpm_shares(&usb_share, &tpm_share)?;
            seal_secret_to_tpm2(
                &self.config.vault_dir,
                &tpm_share,
                TPM_PUB_FILENAME,
                TPM_PRIV_FILENAME,
            )?;
            (combined, VaultBackend::UsbPlusTpm2, true)
        } else {
            (usb_share.clone(), VaultBackend::UsbToken, false)
        };

        let usb_key_fp = provision_usb_token(
            &dev,
            &self.config.usb_partition_label,
            &self.config.usb_mount_point,
            &store.vault_id,
            &usb_share,
            combine_with_tpm2,
        )?;

        if let Some(prev) = old_vmk.as_ref() {
            Self::rewrap_existing_volumes(&mut store, prev, &vmk)?;
        }

        let recovery_wrapped = if !recovery_passphrase.is_empty() {
            let aad = format!("{RECOVERY_VMK_AAD_PREFIX}{}", store.vault_id);
            Some(wrap_with_passphrase(
                recovery_passphrase,
                aad.as_bytes(),
                &vmk,
            )?)
        } else {
            None
        };

        let vmk_fp = key_fingerprint(&vmk);
        let now = Utc::now();
        store.backend = backend;
        store.tpm2_sealed = tpm2_sealed;
        if tpm2_sealed {
            store.tpm2_pub_file = Some(TPM_PUB_FILENAME.to_string());
            store.tpm2_priv_file = Some(TPM_PRIV_FILENAME.to_string());
        } else {
            store.tpm2_pub_file = None;
            store.tpm2_priv_file = None;
        }
        store.usb_token_label = Some(self.config.usb_partition_label.clone());
        store.usb_device_hint = Some(dev.clone());
        store.usb_key_fingerprint = Some(usb_key_fp);
        store.vmk_fingerprint = Some(vmk_fp.clone());
        store.recovery_wrapped_vmk = recovery_wrapped;
        store.updated_at = now;

        self.save_store(&store)?;

        info!(
            vault_id = %store.vault_id,
            device = %dev,
            backend = ?backend,
            "enrolled USB hardware token"
        );

        Ok(VaultEnrollmentReceipt {
            vault_id: store.vault_id,
            backend,
            recovery_key_hex: hex::encode(vmk.as_slice()),
            vmk_fingerprint: vmk_fp,
            tpm2_sealed,
            usb_device: Some(dev),
            usb_label: Some(self.config.usb_partition_label.clone()),
            recovery_passphrase_configured: store.recovery_wrapped_vmk.is_some(),
            enrolled_at: now,
            notes: if combine_with_tpm2 {
                "Vault requires BOTH the enrolled USB key token AND this host's TPM 2.0 to unseal. Store the one-time recovery key offline."
                    .to_string()
            } else {
                "Vault is bound to the enrolled USB key token (CLUSTERNAS_KEY). Store the one-time recovery key offline."
                    .to_string()
            },
        })
    }

    /// Enroll a software passphrase-protected vault (Argon2id + AES-256-GCM wrapped VMK;
    /// plaintext VMK is never written to disk and is held only in zeroized memory while unlocked).
    pub fn enroll_software_passphrase(&self, passphrase: &str) -> Result<VaultEnrollmentReceipt> {
        let mut store = self.load_store()?;
        let old_vmk = if store.backend != VaultBackend::Uninitialized && !store.volumes.is_empty() {
            self.unseal_vmk().ok()
        } else {
            None
        };

        let vmk = generate_random_key(VMK_LEN);
        let vmk_fp = key_fingerprint(&vmk);
        let aad = format!("{RECOVERY_VMK_AAD_PREFIX}{}", store.vault_id);
        let wrapped = wrap_with_passphrase(passphrase, aad.as_bytes(), &vmk)?;

        if let Some(prev) = old_vmk.as_ref() {
            Self::rewrap_existing_volumes(&mut store, prev, &vmk)?;
        }

        let now = Utc::now();
        store.backend = VaultBackend::SoftwarePassphrase;
        store.tpm2_sealed = false;
        store.vmk_fingerprint = Some(vmk_fp.clone());
        store.recovery_wrapped_vmk = Some(wrapped);
        store.updated_at = now;
        self.save_store(&store)?;

        if let Ok(mut guard) = self.unlocked_vmk.write() {
            *guard = Some(vmk.clone());
        }

        Ok(VaultEnrollmentReceipt {
            vault_id: store.vault_id,
            backend: VaultBackend::SoftwarePassphrase,
            recovery_key_hex: hex::encode(vmk.as_slice()),
            vmk_fingerprint: vmk_fp,
            tpm2_sealed: false,
            usb_device: None,
            usb_label: None,
            recovery_passphrase_configured: true,
            enrolled_at: now,
            notes: "Software passphrase vault enrolled. Consider upgrading to USB token or TPM 2.0."
                .to_string(),
        })
    }

    /// Unlock the vault in memory using the configured recovery / software passphrase.
    pub fn unlock_with_passphrase(&self, passphrase: &str) -> Result<()> {
        let vmk = self.unseal_vmk_with_passphrase(passphrase)?;
        if let Ok(mut guard) = self.unlocked_vmk.write() {
            *guard = Some(vmk);
        }
        Ok(())
    }

    /// Clear any in-memory cached VMK (zeroizing its memory).
    pub fn lock(&self) {
        if let Ok(mut guard) = self.unlocked_vmk.write() {
            *guard = None;
        }
    }

    /// Unseal the Vault Master Key using the recovery passphrase stored in `vault.json`.
    pub fn unseal_vmk_with_passphrase(&self, passphrase: &str) -> Result<Zeroizing<Vec<u8>>> {
        let store = self.load_store()?;
        let wrapped = store.recovery_wrapped_vmk.as_ref().ok_or_else(|| {
            anyhow!("No recovery passphrase copy is configured in this vault")
        })?;
        let aad = format!("{RECOVERY_VMK_AAD_PREFIX}{}", store.vault_id);
        let vmk = unwrap_with_passphrase(passphrase, aad.as_bytes(), wrapped)?;
        Self::verify_vmk_fingerprint(&store, &vmk)?;
        Ok(vmk)
    }

    /// Unseal the 32-byte Vault Master Key (VMK) from the configured hardware backend
    /// (`UsbToken`, `UsbPlusTpm2`, `Tpm2Hardware`) or in-memory unlocked software vault.
    /// NEVER writes plaintext VMK to disk.
    pub fn unseal_vmk(&self) -> Result<Zeroizing<Vec<u8>>> {
        let store = self.load_store()?;
        match store.backend {
            VaultBackend::Uninitialized => Err(anyhow!(
                "KeyVault is uninitialized; enroll a USB hardware token or TPM 2.0 first"
            )),
            VaultBackend::Tpm2Hardware => {
                let pub_file = store
                    .tpm2_pub_file
                    .as_deref()
                    .unwrap_or(TPM_PUB_FILENAME);
                let priv_file = store
                    .tpm2_priv_file
                    .as_deref()
                    .unwrap_or(TPM_PRIV_FILENAME);
                let vmk = unseal_secret_from_tpm2(&self.config.vault_dir, pub_file, priv_file)?;
                Self::verify_vmk_fingerprint(&store, &vmk)?;
                Ok(vmk)
            }
            VaultBackend::UsbToken => {
                let label = store
                    .usb_token_label
                    .as_deref()
                    .unwrap_or(&self.config.usb_partition_label);
                let vmk = read_usb_token_key(
                    label,
                    store.usb_device_hint.as_deref(),
                    &self.config.usb_mount_point,
                )?;
                Self::verify_vmk_fingerprint(&store, &vmk)?;
                Ok(vmk)
            }
            VaultBackend::UsbPlusTpm2 => {
                let label = store
                    .usb_token_label
                    .as_deref()
                    .unwrap_or(&self.config.usb_partition_label);
                let usb_share = read_usb_token_key(
                    label,
                    store.usb_device_hint.as_deref(),
                    &self.config.usb_mount_point,
                )?;
                if let Some(expected_usb_fp) = store.usb_key_fingerprint.as_deref() {
                    let actual_usb_fp = key_fingerprint(&usb_share);
                    if !constant_time_eq(actual_usb_fp.as_bytes(), expected_usb_fp.as_bytes()) {
                        return Err(anyhow!(
                            "Attached USB hardware token key share does not match this vault"
                        ));
                    }
                }
                let pub_file = store
                    .tpm2_pub_file
                    .as_deref()
                    .unwrap_or(TPM_PUB_FILENAME);
                let priv_file = store
                    .tpm2_priv_file
                    .as_deref()
                    .unwrap_or(TPM_PRIV_FILENAME);
                let tpm_share =
                    unseal_secret_from_tpm2(&self.config.vault_dir, pub_file, priv_file)?;
                let vmk = combine_usb_and_tpm_shares(&usb_share, &tpm_share)?;
                Self::verify_vmk_fingerprint(&store, &vmk)?;
                Ok(vmk)
            }
            VaultBackend::SoftwarePassphrase => {
                let guard = self
                    .unlocked_vmk
                    .read()
                    .map_err(|_| anyhow!("keyvault lock poisoned"))?;
                let vmk = guard
                    .as_ref()
                    .ok_or_else(|| anyhow!("Software vault is locked; unlock with passphrase first"))?
                    .clone();
                Self::verify_vmk_fingerprint(&store, &vmk)?;
                Ok(vmk)
            }
        }
    }

    /// Generate a fresh 32-byte raw volume key for `target` (e.g. `tank/data`), wrap it under
    /// the VMK with AES-256-GCM, persist it in `vault.json` (`0600`), and return the raw 32 bytes
    /// for piping directly into `zfs create` / `zfs load-key`.
    pub fn generate_and_store_volume_key(&self, target: &str, kind: &str) -> Result<Vec<u8>> {
        let target = target.trim();
        let kind = kind.trim();
        if target.is_empty() {
            return Err(anyhow!("Volume target name cannot be empty"));
        }
        if kind.is_empty() {
            return Err(anyhow!("Volume kind cannot be empty"));
        }

        let mut store = self.load_store()?;
        if store.backend == VaultBackend::Uninitialized {
            if Self::is_tpm2_present() && self.config.tpm2_enabled {
                info!("KeyVault uninitialized and TPM 2.0 detected; auto-enrolling TPM 2.0");
                self.enroll_tpm2()?;
                store = self.load_store()?;
            } else {
                return Err(anyhow!(
                    "KeyVault is uninitialized and no hardware TPM 2.0 (/dev/tpm0) was detected. Enroll a USB hardware token or initialize the vault first."
                ));
            }
        }

        let vmk = self.unseal_vmk()?;
        let raw_key = generate_random_key(VOLUME_KEY_LEN);
        let aad = format!("{VOLUME_KEY_AAD_PREFIX}{target}");
        let (nonce_b64, ciphertext_b64) = aes_gcm_wrap(&vmk, aad.as_bytes(), &raw_key)?;

        let now = Utc::now();
        let entry = WrappedVolumeKey {
            target: target.to_string(),
            kind: kind.to_string(),
            key_id: Uuid::new_v4().to_string(),
            nonce_b64,
            ciphertext_b64,
            key_sha256: key_fingerprint(&raw_key),
            enrolled_at: now,
            rotated_at: None,
        };

        store.volumes.insert(target.to_string(), entry);
        store.updated_at = now;
        self.save_store(&store)?;

        Ok(raw_key.to_vec())
    }

    /// Retrieve and unwrap the raw 32-byte volume key for `target`.
    pub fn retrieve_volume_key(&self, target: &str) -> Result<Vec<u8>> {
        let store = self.load_store()?;
        let entry = store
            .volumes
            .get(target)
            .ok_or_else(|| anyhow!("No enrolled volume key found for target '{target}'"))?;
        let vmk = self.unseal_vmk()?;
        let aad = format!("{VOLUME_KEY_AAD_PREFIX}{target}");
        let raw = aes_gcm_unwrap(&vmk, aad.as_bytes(), &entry.nonce_b64, &entry.ciphertext_b64)?;

        let actual_sha = key_fingerprint(&raw);
        if !constant_time_eq(actual_sha.as_bytes(), entry.key_sha256.as_bytes()) {
            return Err(anyhow!(
                "Volume key integrity check (SHA-256) failed for '{target}'"
            ));
        }

        Ok(raw.to_vec())
    }

    /// Generate a new 32-byte key for an already-enrolled `target`, replace the wrapped entry
    /// in `vault.json` (`0600`), and return the new raw 32 bytes.
    pub fn rotate_volume_key(&self, target: &str) -> Result<Vec<u8>> {
        let mut store = self.load_store()?;
        let existing = store
            .volumes
            .get(target)
            .cloned()
            .ok_or_else(|| anyhow!("Cannot rotate key: target '{target}' is not enrolled"))?;

        let vmk = self.unseal_vmk()?;
        let new_raw = generate_random_key(VOLUME_KEY_LEN);
        let aad = format!("{VOLUME_KEY_AAD_PREFIX}{target}");
        let (nonce_b64, ciphertext_b64) = aes_gcm_wrap(&vmk, aad.as_bytes(), &new_raw)?;

        let now = Utc::now();
        let rotated = WrappedVolumeKey {
            target: existing.target,
            kind: existing.kind,
            key_id: Uuid::new_v4().to_string(),
            nonce_b64,
            ciphertext_b64,
            key_sha256: key_fingerprint(&new_raw),
            enrolled_at: existing.enrolled_at,
            rotated_at: Some(now),
        };

        store.volumes.insert(target.to_string(), rotated);
        store.updated_at = now;
        self.save_store(&store)?;

        info!(target, "rotated volume encryption key in keyvault");
        Ok(new_raw.to_vec())
    }

    /// List metadata for all enrolled volume keys without exposing raw key bytes.
    pub fn list_enrolled_volumes(&self) -> Result<Vec<EnrolledVolumeKey>> {
        let store = self.load_store()?;
        let unlocked = self.is_vault_unlocked_quick(&store);
        let volumes = store
            .volumes
            .values()
            .map(|v| EnrolledVolumeKey {
                target: v.target.clone(),
                kind: v.kind.clone(),
                key_id: v.key_id.clone(),
                backend: store.backend,
                unlocked,
                enrolled_at: v.enrolled_at,
            })
            .collect();
        Ok(volumes)
    }

    fn is_vault_unlocked_quick(&self, store: &VaultStore) -> bool {
        match store.backend {
            VaultBackend::Uninitialized => false,
            VaultBackend::Tpm2Hardware => Self::is_tpm2_present() && store.tpm2_sealed,
            VaultBackend::UsbToken => {
                let label = store
                    .usb_token_label
                    .as_deref()
                    .unwrap_or(&self.config.usb_partition_label);
                is_usb_token_attached(label, store.usb_device_hint.as_deref())
            }
            VaultBackend::UsbPlusTpm2 => {
                let label = store
                    .usb_token_label
                    .as_deref()
                    .unwrap_or(&self.config.usb_partition_label);
                Self::is_tpm2_present()
                    && store.tpm2_sealed
                    && is_usb_token_attached(label, store.usb_device_hint.as_deref())
            }
            VaultBackend::SoftwarePassphrase => self
                .unlocked_vmk
                .read()
                .map(|g| g.is_some())
                .unwrap_or(false),
        }
    }

    /// Build a complete `HardwareTokenStatus` combining TPM 2.0 detection, attached USB tokens,
    /// enrolled volumes, and boot GELI status.
    pub fn status(
        &self,
        mut usb_tokens: Vec<UsbTokenDevice>,
        boot_geli: BootGeliStatus,
    ) -> Result<HardwareTokenStatus> {
        let store = self.load_store()?;
        let tpm2_present = Self::is_tpm2_present();
        let expected_label = store
            .usb_token_label
            .as_deref()
            .unwrap_or(&self.config.usb_partition_label);

        let mut token_present_via_list = false;
        for tok in &mut usb_tokens {
            let label_matches = tok
                .label
                .as_deref()
                .map(|l| l == expected_label)
                .unwrap_or(false);
            let dev_matches = store.usb_device_hint.as_deref().is_some()
                && tok.block_device.as_deref() == store.usb_device_hint.as_deref();
            if label_matches || (tok.enrolled && dev_matches) {
                tok.enrolled = true;
                token_present_via_list = true;
            }
        }

        let vault_unlocked = match store.backend {
            VaultBackend::UsbToken => {
                token_present_via_list || self.is_vault_unlocked_quick(&store)
            }
            VaultBackend::UsbPlusTpm2 => {
                tpm2_present
                    && store.tpm2_sealed
                    && (token_present_via_list || self.is_vault_unlocked_quick(&store))
            }
            _ => self.is_vault_unlocked_quick(&store),
        };

        let enrolled_volumes = store
            .volumes
            .values()
            .map(|v| EnrolledVolumeKey {
                target: v.target.clone(),
                kind: v.kind.clone(),
                key_id: v.key_id.clone(),
                backend: store.backend,
                unlocked: vault_unlocked,
                enrolled_at: v.enrolled_at,
            })
            .collect();

        Ok(HardwareTokenStatus {
            tpm2_present,
            tpm2_device: tpm2_device_path(),
            tpm2_sealed: store.tpm2_sealed,
            usb_tokens,
            active_vault_backend: store.backend,
            vault_unlocked,
            enrolled_volumes,
            boot_geli,
        })
    }

    /// Export an Argon2 + AES-256-GCM encrypted JSON recovery kit containing the VMK and all
    /// unwrapped volume keys for offline disaster recovery.
    pub fn export_recovery_kit(&self, passphrase: &str) -> Result<String> {
        if passphrase.len() < 8 {
            return Err(anyhow!(
                "Recovery kit passphrase must be at least 8 characters"
            ));
        }

        let store = self.load_store()?;
        if store.backend == VaultBackend::Uninitialized {
            return Err(anyhow!(
                "Cannot export recovery kit: KeyVault is uninitialized"
            ));
        }

        let vmk = self.unseal_vmk()?;
        let mut volumes = Vec::with_capacity(store.volumes.len());

        for (target, entry) in &store.volumes {
            let aad = format!("{VOLUME_KEY_AAD_PREFIX}{target}");
            let raw =
                aes_gcm_unwrap(&vmk, aad.as_bytes(), &entry.nonce_b64, &entry.ciphertext_b64)
                    .with_context(|| format!("unwrapping volume key for '{target}'"))?;
            let actual_sha = key_fingerprint(&raw);
            if !constant_time_eq(actual_sha.as_bytes(), entry.key_sha256.as_bytes()) {
                warn!(target, "volume key checksum mismatch during recovery export");
                return Err(anyhow!("Integrity check failed for volume '{target}'"));
            }
            volumes.push(RecoveryVolumeEntry {
                target: entry.target.clone(),
                kind: entry.kind.clone(),
                key_id: entry.key_id.clone(),
                raw_key_hex: hex::encode(raw.as_slice()),
                enrolled_at: entry.enrolled_at,
            });
        }

        let payload = RecoveryKitPayload {
            schema_version: 1,
            vault_id: store.vault_id,
            backend: store.backend,
            exported_at: Utc::now(),
            vmk_hex: hex::encode(vmk.as_slice()),
            vmk_fingerprint: key_fingerprint(&vmk),
            volumes,
        };

        encrypt_recovery_kit(&payload, passphrase)
    }

    /// Decrypt and verify an exported JSON recovery kit using its passphrase.
    pub fn decrypt_recovery_kit(kit_json: &str, passphrase: &str) -> Result<RecoveryKitPayload> {
        decrypt_recovery_kit(kit_json, passphrase)
    }

    /// Plan a safe FreeBSD boot disk GELI migration to a removable USB hardware keyfile.
    pub fn plan_boot_geli_migration(
        &self,
        boot_geli: &BootGeliStatus,
        usb_tokens: &[UsbTokenDevice],
        keep_recovery_slot: bool,
    ) -> BootMigrationPlan {
        boot_geli::plan_boot_geli_migration(&self.config, boot_geli, usb_tokens, keep_recovery_slot)
    }

    /// Execute a FreeBSD boot disk GELI migration. Refuses unless a verified removable `da*`
    /// USB device is present and `geli backup` succeeds first.
    pub fn execute_boot_geli_migration(
        &self,
        boot_geli: &BootGeliStatus,
        usb_tokens: &[UsbTokenDevice],
        keep_recovery_slot: bool,
        current_passphrase: Option<&str>,
    ) -> Result<String> {
        boot_geli::execute_boot_geli_migration(
            &self.config,
            boot_geli,
            usb_tokens,
            keep_recovery_slot,
            current_passphrase,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot_geli::merge_loader_conf;
    use clusternas_core::UsbTokenKind;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_config(base: &PathBuf) -> KeyVaultConfig {
        KeyVaultConfig {
            backend: VaultBackend::Uninitialized,
            vault_dir: base.join("vault"),
            usb_partition_label: "CLUSTERNAS_KEY".to_string(),
            usb_mount_point: base.join("usb-mount"),
            tpm2_enabled: false,
            auto_unlock_on_boot: true,
        }
    }

    fn sample_boot_geli() -> BootGeliStatus {
        BootGeliStatus {
            provider: Some("nda0p3".to_string()),
            algorithm: Some("AES-XTS".to_string()),
            key_length: Some(256),
            flags: vec!["BOOT".to_string()],
            usb_boot_key_enrolled: false,
            backup_metadata_path: None,
            notes: "Boot root GELI".to_string(),
        }
    }

    #[test]
    fn aes_gcm_wrap_and_aad_binding() {
        let key = generate_random_key(32);
        let secret = generate_random_key(32);
        let (nonce, ct) = aes_gcm_wrap(&key, b"target:tank/data", &secret).unwrap();

        let unwrapped = aes_gcm_unwrap(&key, b"target:tank/data", &nonce, &ct).unwrap();
        assert_eq!(unwrapped.as_slice(), secret.as_slice());

        // Wrong AAD must fail authentication
        assert!(aes_gcm_unwrap(&key, b"target:tank/other", &nonce, &ct).is_err());

        // Wrong key must fail authentication
        let wrong_key = generate_random_key(32);
        assert!(aes_gcm_unwrap(&wrong_key, b"target:tank/data", &nonce, &ct).is_err());
    }

    #[test]
    fn usb_tpm_share_combiner_is_deterministic_and_sensitive() {
        let usb = vec![0x11u8; 32];
        let tpm = vec![0x22u8; 32];
        let vmk1 = combine_usb_and_tpm_shares(&usb, &tpm).unwrap();
        let vmk2 = combine_usb_and_tpm_shares(&usb, &tpm).unwrap();
        assert_eq!(vmk1.as_slice(), vmk2.as_slice());
        assert_eq!(vmk1.len(), 32);

        // Changing 1 bit of either share changes the derived VMK completely
        let mut tpm_modified = tpm.clone();
        tpm_modified[0] ^= 0x01;
        let vmk3 = combine_usb_and_tpm_shares(&usb, &tpm_modified).unwrap();
        assert_ne!(vmk1.as_slice(), vmk3.as_slice());
    }

    #[test]
    fn volume_key_lifecycle_and_recovery_kit_roundtrip() {
        let tmp = TempDirGuard::new("clusternas-kv-lifecycle");
        let mgr = KeyVaultManager::new(test_config(&tmp.0));

        // Uninitialized vault with tpm2_enabled=false must fail clearly
        assert!(mgr
            .generate_and_store_volume_key("tank/s3", "zfs_dataset")
            .is_err());

        // Enroll software passphrase vault
        let receipt = mgr
            .enroll_software_passphrase("correct-horse-battery-staple")
            .unwrap();
        assert_eq!(receipt.backend, VaultBackend::SoftwarePassphrase);
        assert_eq!(receipt.recovery_key_hex.len(), 64);

        // Verify vault.json permissions are 0600 on Unix
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(mgr.vault_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Generate, retrieve, and rotate volume keys
        let key1 = mgr
            .generate_and_store_volume_key("tank/s3", "zfs_dataset")
            .unwrap();
        assert_eq!(key1.len(), 32);
        let retrieved = mgr.retrieve_volume_key("tank/s3").unwrap();
        assert_eq!(key1, retrieved);

        let key2 = mgr
            .generate_and_store_volume_key("tank/webdav", "zfs_dataset")
            .unwrap();
        assert_ne!(key1, key2);

        let rotated = mgr.rotate_volume_key("tank/s3").unwrap();
        assert_ne!(rotated, key1);
        assert_eq!(mgr.retrieve_volume_key("tank/s3").unwrap(), rotated);

        let listed = mgr.list_enrolled_volumes().unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|v| v.unlocked));

        // Export encrypted recovery kit and roundtrip decrypt
        let kit_json = mgr.export_recovery_kit("offline-recovery-pass!").unwrap();
        assert!(KeyVaultManager::decrypt_recovery_kit(&kit_json, "wrong-passphrase").is_err());

        let payload =
            KeyVaultManager::decrypt_recovery_kit(&kit_json, "offline-recovery-pass!").unwrap();
        assert_eq!(payload.vault_id, receipt.vault_id);
        assert_eq!(payload.vmk_hex, receipt.recovery_key_hex);
        assert_eq!(payload.volumes.len(), 2);
        let s3_entry = payload
            .volumes
            .iter()
            .find(|v| v.target == "tank/s3")
            .unwrap();
        assert_eq!(s3_entry.raw_key_hex, hex::encode(&rotated));

        // Locking clears in-memory VMK; unlocking with passphrase restores access
        mgr.lock();
        assert!(mgr.retrieve_volume_key("tank/s3").is_err());
        assert!(mgr.unlock_with_passphrase("wrong-passphrase").is_err());
        mgr.unlock_with_passphrase("correct-horse-battery-staple")
            .unwrap();
        assert_eq!(mgr.retrieve_volume_key("tank/s3").unwrap(), rotated);
    }

    #[test]
    fn usb_device_validation_blocks_internal_disks() {
        assert_eq!(validate_removable_usb_device("da0").unwrap(), "da0");
        assert_eq!(validate_removable_usb_device("/dev/da12").unwrap(), "da12");

        // Must reject internal NVMe / SATA / partitions / traversal
        assert!(validate_removable_usb_device("nda0").is_err());
        assert!(validate_removable_usb_device("/dev/nda0").is_err());
        assert!(validate_removable_usb_device("ada0").is_err());
        assert!(validate_removable_usb_device("/dev/ada1").is_err());
        assert!(validate_removable_usb_device("nvd0").is_err());
        assert!(validate_removable_usb_device("da0p1").is_err());
        assert!(validate_removable_usb_device("da").is_err());
        assert!(validate_removable_usb_device("../da0").is_err());
    }

    #[test]
    fn enroll_usb_refuses_internal_disks() {
        let tmp = TempDirGuard::new("clusternas-kv-usb-guard");
        let mgr = KeyVaultManager::new(test_config(&tmp.0));

        assert!(mgr.enroll_usb_token("nda0", "recovery-passphrase", false).is_err());
        assert!(mgr.enroll_usb_token("ada0", "recovery-passphrase", false).is_err());
    }

    #[test]
    fn boot_geli_migration_safety_refusals_and_plan() {
        let tmp = TempDirGuard::new("clusternas-kv-geli");
        let mgr = KeyVaultManager::new(test_config(&tmp.0));
        let boot_geli = sample_boot_geli();

        // 1. No USB tokens -> not ready & execute must refuse
        let plan_empty = mgr.plan_boot_geli_migration(&boot_geli, &[], true);
        assert!(!plan_empty.ready_to_execute);
        assert!(plan_empty.usb_device.is_none());
        assert!(mgr
            .execute_boot_geli_migration(&boot_geli, &[], true, None)
            .is_err());

        // 2. Non-MassStorageKey (FIDO2) or spoofed internal disk (nda0) -> must refuse!
        let bad_tokens = vec![
            UsbTokenDevice {
                ugen: "ugen0.2".into(),
                vendor: "Yubico".into(),
                product: "YubiKey".into(),
                vendor_id: "1050".into(),
                product_id: "0407".into(),
                block_device: None,
                token_kind: UsbTokenKind::Fido2OrPiv,
                enrolled: false,
                label: None,
            },
            UsbTokenDevice {
                ugen: "ugen0.3".into(),
                vendor: "Spoof".into(),
                product: "Internal".into(),
                vendor_id: "0000".into(),
                product_id: "0000".into(),
                block_device: Some("nda0".into()),
                token_kind: UsbTokenKind::MassStorageKey,
                enrolled: true,
                label: Some("CLUSTERNAS_KEY".into()),
            },
        ];
        let plan_bad = mgr.plan_boot_geli_migration(&boot_geli, &bad_tokens, true);
        assert!(!plan_bad.ready_to_execute);
        assert!(mgr
            .execute_boot_geli_migration(&boot_geli, &bad_tokens, true, None)
            .is_err());

        // 3. Valid removable da0 MassStorageKey -> plan ready with backup + loader.conf + setkey
        let good_tokens = vec![UsbTokenDevice {
            ugen: "ugen0.4".into(),
            vendor: "SanDisk".into(),
            product: "Ultra Fit".into(),
            vendor_id: "0781".into(),
            product_id: "5583".into(),
            block_device: Some("da0".into()),
            token_kind: UsbTokenKind::MassStorageKey,
            enrolled: true,
            label: Some("CLUSTERNAS_KEY".into()),
        }];
        let plan_ok = mgr.plan_boot_geli_migration(&boot_geli, &good_tokens, true);
        assert!(plan_ok.ready_to_execute);
        assert_eq!(plan_ok.provider.as_deref(), Some("nda0p3"));
        assert_eq!(plan_ok.usb_device.as_deref(), Some("da0"));
        assert!(plan_ok
            .commands_preview
            .iter()
            .any(|c| c.starts_with("geli backup nda0p3 ")));
        assert!(plan_ok
            .commands_preview
            .iter()
            .any(|c| c.contains("geli_nda0p3_keyfile0_load=\"YES\"")));
        assert!(plan_ok
            .commands_preview
            .iter()
            .any(|c| c.contains("geli setkey -n 1")));

        // 4. loader.conf merge is idempotent
        let initial = "zfs_load=\"YES\"\n";
        let merged1 = merge_loader_conf(initial, "nda0p3", "/boot/geli/geli_nda0p3.key");
        let merged2 = merge_loader_conf(&merged1, "nda0p3", "/boot/geli/geli_nda0p3.key");
        assert_eq!(merged1, merged2);
        assert!(merged1.contains("zfs_load=\"YES\""));
        assert!(merged1.contains("geli_nda0p3_keyfile0_name=\"/boot/geli/geli_nda0p3.key\""));
    }
}
