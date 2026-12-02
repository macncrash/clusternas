use anyhow::{anyhow, bail, Result};
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

const RESERVED_POOL_NAMES: &[&str] = &[
    "mirror", "raidz", "raidz1", "raidz2", "raidz3", "spare", "spares", "log", "logs", "cache",
    "special", "dedup", "draid",
];

fn device_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z]{2,6}[0-9]{1,3}$").expect("valid device regex"))
}

fn pool_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_.-]{0,63}$").expect("valid pool regex"))
}

fn dataset_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^[A-Za-z][A-Za-z0-9_.-]{0,63}(/[A-Za-z0-9_.:-]+)*$")
            .expect("valid dataset regex")
    })
}

fn snap_component_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_.:-]{1,128}$").expect("valid snap regex"))
}

fn compression_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9-]{2,20}$").expect("valid compression regex"))
}

fn quota_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(none|[0-9]+[KMGTPkmgtp]?[Bb]?)$").expect("valid quota regex"))
}

fn recordsize_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9]+[KMkm]?$").expect("valid recordsize regex"))
}

fn mountpoint_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(none|legacy|/[A-Za-z0-9_./-]{1,255})$").expect("valid mountpoint regex")
    })
}

fn service_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]{1,64}$").expect("valid service regex"))
}

/// Normalize and strictly validate a FreeBSD whole-disk device name (e.g. `ada0`, `nda0`, `da0`).
/// Accepts an optional leading `/dev/` and returns the normalized bare device name.
pub fn validate_device_name(device: &str) -> Result<String> {
    let stripped = device.strip_prefix("/dev/").unwrap_or(device);
    if !device_re().is_match(stripped) {
        bail!("invalid device name '{}': must match [a-z]{{2,6}}[0-9]{{1,3}}", device);
    }
    Ok(stripped.to_string())
}

/// Validate a ZFS pool name strictly against injection and reserved keywords.
pub fn validate_pool_name(name: &str) -> Result<()> {
    if !pool_re().is_match(name) {
        bail!("invalid ZFS pool name '{}'", name);
    }
    if name.contains("..") {
        bail!("invalid ZFS pool name '{}': cannot contain '..'", name);
    }
    let lower = name.to_ascii_lowercase();
    if RESERVED_POOL_NAMES.contains(&lower.as_str()) {
        bail!("invalid ZFS pool name '{}': reserved keyword", name);
    }
    Ok(())
}

/// Validate a ZFS dataset name (including pool root names such as `tank` or `tank/s3`).
pub fn validate_dataset_name(name: &str) -> Result<()> {
    if !dataset_re().is_match(name) || name.contains("..") || name.contains('@') {
        bail!("invalid ZFS dataset name '{}'", name);
    }
    if let Some(pool) = name.split('/').next() {
        validate_pool_name(pool)?;
    }
    Ok(())
}

/// Validate the snapshot name portion after `@`.
pub fn validate_snapshot_name(snap_name: &str) -> Result<()> {
    if !snap_component_re().is_match(snap_name) || snap_name.contains("..") {
        bail!("invalid ZFS snapshot name '{}'", snap_name);
    }
    Ok(())
}

/// Validate a full snapshot name (`dataset@snap`) and return `(dataset, snap)`.
pub fn validate_snapshot_full_name(full_name: &str) -> Result<(String, String)> {
    let mut parts = full_name.split('@');
    let dataset = parts
        .next()
        .ok_or_else(|| anyhow!("invalid snapshot name '{}'", full_name))?;
    let snap = parts
        .next()
        .ok_or_else(|| anyhow!("invalid snapshot name '{}': missing '@'", full_name))?;
    if parts.next().is_some() {
        bail!("invalid snapshot name '{}': multiple '@' characters", full_name);
    }
    validate_dataset_name(dataset)?;
    validate_snapshot_name(snap)?;
    Ok((dataset.to_string(), snap.to_string()))
}

pub fn validate_compression(value: &str) -> Result<()> {
    if !compression_re().is_match(value) {
        bail!("invalid ZFS compression value '{}'", value);
    }
    Ok(())
}

pub fn validate_quota(value: &str) -> Result<()> {
    if !quota_re().is_match(value) {
        bail!("invalid ZFS quota value '{}'", value);
    }
    Ok(())
}

pub fn validate_recordsize(value: &str) -> Result<()> {
    if !recordsize_re().is_match(value) {
        bail!("invalid ZFS recordsize value '{}'", value);
    }
    Ok(())
}

pub fn validate_mountpoint(value: &str) -> Result<()> {
    if !mountpoint_re().is_match(value) || value.contains("..") {
        bail!("invalid ZFS mountpoint value '{}'", value);
    }
    Ok(())
}

pub fn validate_smart_mode(mode: &str) -> Result<&'static str> {
    match mode.to_ascii_lowercase().as_str() {
        "short" => Ok("short"),
        "long" => Ok("long"),
        _ => bail!("invalid SMART self-test mode '{}': expected 'short' or 'long'", mode),
    }
}

pub fn validate_service_name(service: &str) -> Result<()> {
    if !service_re().is_match(service) {
        bail!("invalid service name '{}'", service);
    }
    Ok(())
}

pub fn validate_service_action(action: &str) -> Result<&'static str> {
    match action {
        "start" => Ok("start"),
        "stop" => Ok("stop"),
        "restart" => Ok("restart"),
        "reload" => Ok("reload"),
        "status" => Ok("status"),
        "onestart" => Ok("onestart"),
        "onestop" => Ok("onestop"),
        "onerestart" => Ok("onerestart"),
        "onestatus" => Ok("onestatus"),
        _ => bail!("invalid service action '{}'", action),
    }
}

pub fn validate_raw_key(raw_key: &[u8]) -> Result<()> {
    if raw_key.len() != 32 {
        bail!(
            "invalid raw ZFS encryption key length: expected 32 bytes, got {}",
            raw_key.len()
        );
    }
    Ok(())
}

/// Hard-coded boot NVMe guard (`nda1`) plus membership checks.
pub fn is_protected_boot_disk(device: &str) -> bool {
    let bare = device.strip_prefix("/dev/").unwrap_or(device);
    bare == "nda1" || bare.starts_with("nda1p") || bare.starts_with("nda1s")
}

pub fn ensure_disk_wipe_allowed(
    device: &str,
    protected_pool_disks: &HashSet<String>,
) -> Result<String> {
    let clean = validate_device_name(device)?;
    if is_protected_boot_disk(&clean) {
        bail!("refusing to wipe protected boot disk '{}'", clean);
    }
    if protected_pool_disks.contains(&clean) {
        bail!(
            "refusing to wipe disk '{}': currently a member of an imported ZFS pool",
            clean
        );
    }
    Ok(clean)
}

pub fn ensure_not_zroot_pool(name: &str) -> Result<()> {
    validate_pool_name(name)?;
    if name == "zroot" {
        bail!("refusing destructive operation on protected boot pool 'zroot'");
    }
    Ok(())
}

pub fn ensure_not_zroot_dataset(name: &str) -> Result<()> {
    validate_dataset_name(name)?;
    if name == "zroot" || name.starts_with("zroot/") {
        bail!(
            "refusing destructive operation on protected boot dataset '{}'",
            name
        );
    }
    Ok(())
}
