use crate::crypto::generate_random_key;
use crate::tpm2::{ensure_private_dir, privileged_command, set_mode};
use crate::usb::{
    resolve_usb_partition_device, validate_removable_usb_device, MountGuard,
};
use anyhow::{anyhow, Context, Result};
use clusternas_core::{BootGeliStatus, KeyVaultConfig, UsbTokenDevice, UsbTokenKind};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tracing::{info, warn};

pub const GELI_BOOT_KEY_LEN: usize = 64;
const LOADER_CONF_PATH: &str = "/boot/loader.conf";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootMigrationPlan {
    pub provider: Option<String>,
    pub usb_device: Option<String>,
    pub keep_recovery_slot: bool,
    pub backup_path: PathBuf,
    pub commands_preview: Vec<String>,
    pub warnings: Vec<String>,
    pub ready_to_execute: bool,
}

/// Sanitize a GELI provider name (e.g. `nda0p3`, `ada0p3`, `gpt/zfs0`).
fn sanitize_provider(provider: &str) -> Result<String> {
    let trimmed = provider.trim().strip_prefix("/dev/").unwrap_or(provider.trim());
    let trimmed = trimmed.strip_suffix(".eli").unwrap_or(trimmed);
    if trimmed.is_empty()
        || trimmed.contains("..")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'))
    {
        return Err(anyhow!("Invalid GELI provider name: '{provider}'"));
    }
    Ok(trimmed.to_string())
}

/// Select the first verified removable `MassStorageKey` USB token (`da[0-9]+`).
fn find_verified_usb_token<'a>(usb_tokens: &'a [UsbTokenDevice]) -> Option<(&'a UsbTokenDevice, String)> {
    // Prefer an already-enrolled MassStorageKey token first, then any valid MassStorageKey da* token
    let candidates = usb_tokens
        .iter()
        .filter(|t| t.token_kind == UsbTokenKind::MassStorageKey);

    let mut fallback = None;
    for token in candidates {
        if let Some(dev) = token.block_device.as_deref() {
            if let Ok(validated) = validate_removable_usb_device(dev) {
                if token.enrolled {
                    return Some((token, validated));
                }
                if fallback.is_none() {
                    fallback = Some((token, validated));
                }
            }
        }
    }
    fallback
}

/// Build a safe, inspectable migration plan for unlocking the FreeBSD GELI boot disk
/// via a removable USB hardware token keyfile + `/boot/loader.conf`.
pub fn plan_boot_geli_migration(
    config: &KeyVaultConfig,
    boot_geli: &BootGeliStatus,
    usb_tokens: &[UsbTokenDevice],
    keep_recovery_slot: bool,
) -> BootMigrationPlan {
    let mut warnings = Vec::new();
    let mut commands_preview = Vec::new();

    let provider = boot_geli
        .provider
        .as_deref()
        .and_then(|p| sanitize_provider(p).ok());

    if provider.is_none() {
        warnings.push(
            "No active GELI boot provider detected (BootGeliStatus.provider is empty). Migration cannot proceed."
                .to_string(),
        );
    }

    let verified_usb = find_verified_usb_token(usb_tokens);
    let usb_device = verified_usb.as_ref().map(|(_, dev)| dev.clone());

    if usb_device.is_none() {
        warnings.push(
            "No removable MassStorageKey USB token (da[0-9]+) detected. Attach a dedicated USB key drive before migrating boot GELI."
                .to_string(),
        );
    }

    let safe_provider_file = provider
        .as_deref()
        .unwrap_or("boot_provider")
        .replace('/', "_");
    let backup_path = config
        .vault_dir
        .join("geli-backups")
        .join(format!("{safe_provider_file}.eli.bak"));

    let keyfile_name = format!("geli_{safe_provider_file}.key");
    let boot_keyfile_path = format!("/boot/geli/{keyfile_name}");
    let usb_keyfile_path = config.usb_mount_point.join(&keyfile_name);

    if let (Some(prov), Some(dev)) = (&provider, &usb_device) {
        let loader_key = prov.replace('/', "_");
        commands_preview.push(format!("geli backup {} {}", prov, backup_path.display()));
        commands_preview.push(format!(
            "mount /dev/gpt/{} {} (or /dev/{}p1)",
            config.usb_partition_label,
            config.usb_mount_point.display(),
            dev
        ));
        commands_preview.push(format!(
            "install -m 0400 <64-byte CSPRNG key> {}",
            usb_keyfile_path.display()
        ));
        commands_preview.push(format!(
            "install -m 0400 {} {}",
            usb_keyfile_path.display(),
            boot_keyfile_path
        ));
        commands_preview.push(format!(
            "loader.conf: geli_{}_keyfile0_load=\"YES\"",
            loader_key
        ));
        commands_preview.push(format!(
            "loader.conf: geli_{}_keyfile0_type=\"{}:geli_keyfile0\"",
            loader_key, prov
        ));
        commands_preview.push(format!(
            "loader.conf: geli_{}_keyfile0_name=\"{}\"",
            loader_key, boot_keyfile_path
        ));

        if keep_recovery_slot {
            commands_preview.push(format!(
                "geli setkey -n 1 -P -K {} {}",
                usb_keyfile_path.display(),
                prov
            ));
            warnings.push(
                "Keeping existing GELI passphrase in slot 0 as emergency recovery while installing hardware keyfile in slot 1."
                    .to_string(),
            );
        } else {
            commands_preview.push(format!(
                "geli setkey -n 0 -P -K {} {}",
                usb_keyfile_path.display(),
                prov
            ));
            warnings.push(
                "CRITICAL: Replacing slot 0 passphrase with keyfile-only unlock. Keep an offline copy of the GELI backup and USB key before rebooting!"
                    .to_string(),
            );
        }

        commands_preview.push(format!("umount {}", config.usb_mount_point.display()));
    }

    if let Some((tok, _)) = verified_usb {
        if !tok.enrolled {
            warnings.push(format!(
                "USB device '{}' is detected as MassStorageKey but not yet enrolled with label '{}'; enroll it in Key Vault first or ensure partition 1 is formatted.",
                tok.block_device.as_deref().unwrap_or("unknown"),
                config.usb_partition_label
            ));
        }
    }

    let ready_to_execute = provider.is_some() && usb_device.is_some();

    BootMigrationPlan {
        provider,
        usb_device,
        keep_recovery_slot,
        backup_path,
        commands_preview,
        warnings,
        ready_to_execute,
    }
}

/// Build idempotent `/boot/loader.conf` configuration lines for a GELI keyfile.
pub fn render_loader_conf_entries(provider: &str, keyfile_path: &str) -> String {
    let key = provider.replace('/', "_");
    format!(
        "# BEGIN CLUSTERNAS GELI {key}\n\
geli_{key}_keyfile0_load=\"YES\"\n\
geli_{key}_keyfile0_type=\"{provider}:geli_keyfile0\"\n\
geli_{key}_keyfile0_name=\"{keyfile_path}\"\n\
# END CLUSTERNAS GELI {key}\n"
    )
}

/// Update loader.conf contents idempotently (replacing any previous ClusterNAS block for `provider`).
pub fn merge_loader_conf(existing: &str, provider: &str, keyfile_path: &str) -> String {
    let key = provider.replace('/', "_");
    let begin_marker = format!("# BEGIN CLUSTERNAS GELI {key}");
    let end_marker = format!("# END CLUSTERNAS GELI {key}");
    let block = render_loader_conf_entries(provider, keyfile_path);

    let mut out = String::new();
    let mut in_block = false;
    for line in existing.lines() {
        if line.trim() == begin_marker {
            in_block = true;
            continue;
        }
        if in_block {
            if line.trim() == end_marker {
                in_block = false;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }

    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&block);
    out
}

/// Execute boot disk GELI migration to a hardware USB keyfile.
///
/// Safety guarantees:
/// 1. Refuses unless a verified removable `da[0-9]+` `MassStorageKey` USB device is present.
/// 2. Refuses unless `geli backup <provider> <backup_path>` succeeds AND creates a non-empty backup first.
/// 3. Never logs passphrases or places passphrases in command-line arguments.
pub fn execute_boot_geli_migration(
    config: &KeyVaultConfig,
    boot_geli: &BootGeliStatus,
    usb_tokens: &[UsbTokenDevice],
    keep_recovery_slot: bool,
    current_passphrase: Option<&str>,
) -> Result<String> {
    let plan = plan_boot_geli_migration(config, boot_geli, usb_tokens, keep_recovery_slot);

    let provider = plan.provider.clone().ok_or_else(|| {
        anyhow!("Boot GELI migration refused: no active GELI boot provider detected")
    })?;
    let usb_dev = plan.usb_device.clone().ok_or_else(|| {
        anyhow!(
            "Boot GELI migration refused: no verified removable da[0-9]+ MassStorageKey USB device attached"
        )
    })?;

    // Re-validate explicitly to guarantee no internal disk can ever be touched
    let validated_dev = validate_removable_usb_device(&usb_dev)?;
    if !plan.ready_to_execute {
        return Err(anyhow!(
            "Boot GELI migration refused: plan is not ready to execute ({})",
            plan.warnings.join("; ")
        ));
    }

    // Step 1: Mandatory GELI metadata backup BEFORE touching any key slots
    if let Some(parent) = plan.backup_path.parent() {
        ensure_private_dir(parent)?;
    }
    let backup_str = plan.backup_path.to_string_lossy().to_string();
    let backup_out = privileged_command("geli", &["backup", &provider, &backup_str])
        .output()
        .context("executing `geli backup`")?;

    if !backup_out.status.success() {
        let stderr = String::from_utf8_lossy(&backup_out.stderr);
        return Err(anyhow!(
            "Boot GELI migration aborted: mandatory `geli backup` failed ({}): {}",
            backup_out.status,
            stderr.trim()
        ));
    }

    let backup_meta = std::fs::metadata(&plan.backup_path).with_context(|| {
        format!(
            "verifying GELI backup file {}",
            plan.backup_path.display()
        )
    })?;
    if backup_meta.len() == 0 {
        return Err(anyhow!(
            "Boot GELI migration aborted: backup file {} is empty",
            plan.backup_path.display()
        ));
    }
    set_mode(&plan.backup_path, 0o600)?;

    // Step 2: Mount USB token read-write and generate 64-byte CSPRNG keyfile
    let part_dev = resolve_usb_partition_device(&config.usb_partition_label, Some(&validated_dev))?;
    ensure_private_dir(&config.usb_mount_point)?;
    let mp_str = config.usb_mount_point.to_string_lossy().to_string();

    let _ = privileged_command("umount", &["-f", &mp_str]).output();
    let mount_out = privileged_command("mount", &[&part_dev, &mp_str])
        .output()
        .context("mounting USB token read-write for GELI keyfile")?;
    if !mount_out.status.success() {
        let stderr = String::from_utf8_lossy(&mount_out.stderr);
        return Err(anyhow!(
            "Failed to mount USB token {} at {}: {}",
            part_dev,
            mp_str,
            stderr.trim()
        ));
    }
    let guard = MountGuard::new(config.usb_mount_point.clone());

    let key_bytes = generate_random_key(GELI_BOOT_KEY_LEN);
    let safe_name = provider.replace('/', "_");
    let keyfile_name = format!("geli_{safe_name}.key");
    let usb_keyfile = config.usb_mount_point.join(&keyfile_name);

    std::fs::write(&usb_keyfile, key_bytes.as_slice())
        .with_context(|| format!("writing GELI keyfile to {}", usb_keyfile.display()))?;
    set_mode(&usb_keyfile, 0o400)?;

    // Mirror keyfile into /boot/geli for FreeBSD loader.conf
    let boot_geli_dir = Path::new("/boot/geli");
    ensure_private_dir(boot_geli_dir)?;
    let boot_keyfile = boot_geli_dir.join(&keyfile_name);
    std::fs::write(&boot_keyfile, key_bytes.as_slice())
        .with_context(|| format!("writing loader keyfile to {}", boot_keyfile.display()))?;
    set_mode(&boot_keyfile, 0o400)?;

    // Step 3: Run `geli setkey`
    let slot = if keep_recovery_slot { "1" } else { "0" };
    let usb_keyfile_str = usb_keyfile.to_string_lossy().to_string();

    let mut setkey_args: Vec<&str> = vec!["setkey", "-n", slot, "-P", "-K", &usb_keyfile_str];
    if current_passphrase.is_some() {
        setkey_args.push("-j");
        setkey_args.push("-");
    }
    setkey_args.push(&provider);

    let mut cmd = privileged_command("geli", &setkey_args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if current_passphrase.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = cmd.spawn().context("spawning `geli setkey`")?;
    if let Some(pass) = current_passphrase {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(pass.as_bytes())
                .context("writing passphrase to `geli setkey` stdin")?;
        }
    }

    let setkey_out = child
        .wait_with_output()
        .context("waiting for `geli setkey`")?;
    if !setkey_out.status.success() {
        let stderr = String::from_utf8_lossy(&setkey_out.stderr);
        return Err(anyhow!(
            "`geli setkey` failed ({}): {}",
            setkey_out.status,
            stderr.trim()
        ));
    }

    // Step 4: Update /boot/loader.conf (with backup)
    let loader_path = Path::new(LOADER_CONF_PATH);
    let existing_loader = if loader_path.exists() {
        let existing = std::fs::read_to_string(loader_path)
            .with_context(|| format!("reading {}", loader_path.display()))?;
        let loader_bak = config.vault_dir.join("geli-backups/loader.conf.bak");
        let _ = std::fs::write(&loader_bak, &existing);
        let _ = set_mode(&loader_bak, 0o600);
        existing
    } else {
        String::new()
    };

    let updated_loader = merge_loader_conf(
        &existing_loader,
        &provider,
        &boot_keyfile.to_string_lossy(),
    );
    std::fs::write(loader_path, updated_loader)
        .with_context(|| format!("updating {}", loader_path.display()))?;

    let _ = privileged_command("sync", &[]).output();
    if let Err(e) = guard.unmount_now() {
        warn!(error = %e, "failed to cleanly unmount USB token after boot GELI migration");
    }

    let summary = format!(
        "Migrated GELI boot provider '{}' to hardware USB keyfile (device /dev/{}, slot {}, recovery_slot_kept={}). Backup stored at {}. Updated {}.",
        provider,
        validated_dev,
        slot,
        keep_recovery_slot,
        plan.backup_path.display(),
        LOADER_CONF_PATH
    );
    info!("{summary}");
    Ok(summary)
}
