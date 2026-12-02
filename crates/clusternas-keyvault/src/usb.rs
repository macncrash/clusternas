use crate::crypto::{key_fingerprint, VMK_LEN};
use crate::tpm2::{ensure_private_dir, privileged_command, set_mode};
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tracing::{debug, info, warn};
use zeroize::Zeroizing;

pub const USB_KEY_FILENAME: &str = "vmk.key";
pub const USB_METADATA_FILENAME: &str = "token.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsbTokenMetadata {
    pub schema_version: u32,
    pub vault_id: String,
    pub label: String,
    pub key_fingerprint: String,
    pub combined_with_tpm2: bool,
    pub enrolled_at: chrono::DateTime<Utc>,
}

/// Strictly validate that `block_device` names a removable FreeBSD SCSI/USB mass-storage
/// disk (`da[0-9]+`) and NEVER an internal NVMe (`nda*`, `nvd*`) or SATA (`ada*`) disk.
///
/// Accepts `"da0"` or `"/dev/da0"`, returning the canonical bare device name `"da0"`.
pub fn validate_removable_usb_device(block_device: &str) -> Result<String> {
    let trimmed = block_device.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("USB block device name cannot be empty"));
    }
    if trimmed.contains("..") || trimmed.contains(' ') {
        return Err(anyhow!("Invalid block device name: '{trimmed}'"));
    }

    let bare = trimmed.strip_prefix("/dev/").unwrap_or(trimmed);

    // Explicit safety guard against internal system/pool drives
    for forbidden in ["nda", "ada", "nvd", "vtbd", "md", "cd", "zvol"] {
        if bare.starts_with(forbidden) {
            return Err(anyhow!(
                "Refusing to use non-USB / internal disk '{}' as hardware token; only removable da[0-9]+ USB devices are permitted",
                bare
            ));
        }
    }

    let Some(suffix) = bare.strip_prefix("da") else {
        return Err(anyhow!(
            "Invalid USB token device '{}': expected removable FreeBSD USB disk matching da[0-9]+",
            bare
        ));
    };

    if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_digit()) {
        return Err(anyhow!(
            "Invalid USB token device '{}': expected whole disk da[0-9]+ (not a partition)",
            bare
        ));
    }

    Ok(bare.to_string())
}

/// Validate a GPT partition label (alphanumeric, `_`, `-`).
pub fn validate_partition_label(label: &str) -> Result<String> {
    let trimmed = label.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(anyhow!("Invalid partition label length: '{trimmed}'"));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(anyhow!(
            "Invalid partition label '{trimmed}': only ASCII alphanumeric, '_', and '-' allowed"
        ));
    }
    Ok(trimmed.to_string())
}

fn run_checked(program: &str, args: &[&str]) -> Result<String> {
    debug!(program, ?args, "executing system command");
    let output = privileged_command(program, args)
        .output()
        .with_context(|| format!("executing `{program}`"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!(
            "`{} {}` failed ({}): {}",
            program,
            args.join(" "),
            output.status,
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// RAII unmount guard ensuring a mounted USB key partition is always unmounted.
pub struct MountGuard {
    mount_point: PathBuf,
    active: bool,
}

impl MountGuard {
    pub fn new(mount_point: PathBuf) -> Self {
        Self {
            mount_point,
            active: true,
        }
    }

    pub fn unmount_now(mut self) -> Result<()> {
        self.active = false;
        let mp = self.mount_point.to_string_lossy().to_string();
        run_checked("umount", &[&mp])?;
        Ok(())
    }
}

impl Drop for MountGuard {
    fn drop(&mut self) {
        if self.active {
            let mp = self.mount_point.to_string_lossy().to_string();
            if let Err(e) = run_checked("umount", &[&mp]) {
                warn!(mount_point = %mp, error = %e, "best-effort USB unmount failed in Drop");
            }
        }
    }
}

/// Locate the partition device node for an enrolled USB token (`CLUSTERNAS_KEY`).
pub fn resolve_usb_partition_device(label: &str, device_hint: Option<&str>) -> Result<String> {
    let label = validate_partition_label(label)?;
    let gpt_path = format!("/dev/gpt/{label}");
    if Path::new(&gpt_path).exists() {
        return Ok(gpt_path);
    }
    let ufs_path = format!("/dev/ufs/{label}");
    if Path::new(&ufs_path).exists() {
        return Ok(ufs_path);
    }
    if let Some(hint) = device_hint {
        let dev = validate_removable_usb_device(hint)?;
        let part_path = format!("/dev/{dev}p1");
        if Path::new(&part_path).exists() {
            return Ok(part_path);
        }
    }
    Err(anyhow!(
        "Enrolled USB token partition '{}' not found (checked /dev/gpt/{} and /dev/ufs/{}). Insert the hardware key USB stick.",
        label,
        label,
        label
    ))
}

/// Check whether an enrolled USB token partition device node currently exists.
pub fn is_usb_token_attached(label: &str, device_hint: Option<&str>) -> bool {
    resolve_usb_partition_device(label, device_hint).is_ok()
}

/// Partition, format (`GPT` + `freebsd-ufs` + `newfs -U`), mount read-write, write `vmk.key`
/// (`0400`) and metadata, and immediately unmount the removable USB token.
pub fn provision_usb_token(
    block_device: &str,
    partition_label: &str,
    mount_point: &Path,
    vault_id: &str,
    key_share: &[u8],
    combined_with_tpm2: bool,
) -> Result<String> {
    if key_share.len() != VMK_LEN {
        return Err(anyhow!(
            "USB key share must be {} bytes, got {}",
            VMK_LEN,
            key_share.len()
        ));
    }

    let dev = validate_removable_usb_device(block_device)?;
    let label = validate_partition_label(partition_label)?;

    let dev_path = format!("/dev/{dev}");
    if !Path::new(&dev_path).exists() {
        return Err(anyhow!(
            "Removable USB device {} does not exist on this host",
            dev_path
        ));
    }

    ensure_private_dir(mount_point)?;
    let mp_str = mount_point.to_string_lossy().to_string();

    // Best-effort unmount if anything was previously mounted at mount_point
    let _ = run_checked("umount", &["-f", &mp_str]);

    // Wipe existing partition table (ignore error if disk was completely blank)
    let _ = run_checked("gpart", &["destroy", "-F", &dev]);

    // Create GPT partition table and single UFS partition labeled CLUSTERNAS_KEY
    run_checked("gpart", &["create", "-s", "gpt", &dev])?;
    run_checked(
        "gpart",
        &["add", "-t", "freebsd-ufs", "-l", &label, &dev],
    )?;

    let part_dev = format!("/dev/{dev}p1");
    run_checked("newfs", &["-U", "-L", &label, &part_dev])?;

    // Mount read-write strictly for key provisioning
    run_checked("mount", &[&part_dev, &mp_str])?;
    let guard = MountGuard::new(mount_point.to_path_buf());

    let key_path = mount_point.join(USB_KEY_FILENAME);
    std::fs::write(&key_path, key_share)
        .with_context(|| format!("writing key share to {}", key_path.display()))?;
    set_mode(&key_path, 0o400)?;

    let fingerprint = key_fingerprint(key_share);
    let meta = UsbTokenMetadata {
        schema_version: 1,
        vault_id: vault_id.to_string(),
        label: label.clone(),
        key_fingerprint: fingerprint.clone(),
        combined_with_tpm2,
        enrolled_at: Utc::now(),
    };
    let meta_path = mount_point.join(USB_METADATA_FILENAME);
    std::fs::write(&meta_path, serde_json::to_vec_pretty(&meta)?)
        .with_context(|| format!("writing metadata to {}", meta_path.display()))?;
    set_mode(&meta_path, 0o400)?;

    // Flush buffers and cleanly unmount
    let _ = run_checked("sync", &[]);
    guard.unmount_now()?;

    info!(
        device = %dev,
        label = %label,
        combined_with_tpm2,
        "provisioned ClusterNAS USB hardware key token"
    );

    Ok(fingerprint)
}

/// Mount the USB hardware token read-only, read `vmk.key` into `Zeroizing<Vec<u8>>`,
/// and immediately unmount.
pub fn read_usb_token_key(
    partition_label: &str,
    device_hint: Option<&str>,
    mount_point: &Path,
) -> Result<Zeroizing<Vec<u8>>> {
    let part_dev = resolve_usb_partition_device(partition_label, device_hint)?;
    ensure_private_dir(mount_point)?;
    let mp_str = mount_point.to_string_lossy().to_string();

    // Best-effort clear stale mount
    let _ = run_checked("umount", &["-f", &mp_str]);

    run_checked("mount", &["-o", "ro", &part_dev, &mp_str])?;
    let guard = MountGuard::new(mount_point.to_path_buf());

    let key_path = mount_point.join(USB_KEY_FILENAME);
    let raw = std::fs::read(&key_path).with_context(|| {
        format!(
            "reading USB key file {} from {}",
            key_path.display(),
            part_dev
        )
    })?;
    let key = Zeroizing::new(raw);

    guard.unmount_now()?;

    if key.len() != VMK_LEN {
        return Err(anyhow!(
            "USB token key file has invalid length {} (expected {} bytes)",
            key.len(),
            VMK_LEN
        ));
    }

    Ok(key)
}
