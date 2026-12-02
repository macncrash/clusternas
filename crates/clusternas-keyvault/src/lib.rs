pub mod boot_geli;
pub mod crypto;
pub mod tpm2;
pub mod usb;
pub mod vault;

pub use boot_geli::BootMigrationPlan;
pub use crypto::{
    combine_usb_and_tpm_shares, decrypt_recovery_kit, encrypt_recovery_kit, PassphraseWrappedKey,
    RecoveryKitEnvelope, RecoveryKitPayload, RecoveryVolumeEntry,
};
pub use tpm2::{is_tpm2_present, tpm2_device_path, TPM2_DEVICE_PATH};
pub use usb::{validate_partition_label, validate_removable_usb_device};
pub use vault::{KeyVaultManager, VaultEnrollmentReceipt, VaultStore, WrappedVolumeKey};
