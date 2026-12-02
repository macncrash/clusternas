use anyhow::{anyhow, Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tracing::{debug, info};
use zeroize::Zeroizing;

use std::sync::Mutex;

pub const TPM2_DEVICE_PATH: &str = "/dev/tpm0";

/// Serialize hardware `/dev/tpm0` access so concurrent requests never exhaust the
/// 3 transient object context slots on raw TPM 2.0 without `tpm2-abrmd`.
static TPM2_LOCK: Mutex<()> = Mutex::new(());

fn flush_tpm2_transient() {
    let _ = run_tpm2_cmd("tpm2_flushcontext", &["-t"], None);
    let _ = run_tpm2_cmd("tpm2_flushcontext", &["-l"], None);
    let _ = run_tpm2_cmd("tpm2_flushcontext", &["-s"], None);
}

struct TpmFlushGuard;

impl Drop for TpmFlushGuard {
    fn drop(&mut self) {
        flush_tpm2_transient();
    }
}

/// Returns true if a hardware TPM 2.0 character device (`/dev/tpm0`) is present.
pub fn is_tpm2_present() -> bool {
    Path::new(TPM2_DEVICE_PATH).exists()
}

/// Returns `Some("/dev/tpm0")` if present on the host.
pub fn tpm2_device_path() -> Option<String> {
    if is_tpm2_present() {
        Some(TPM2_DEVICE_PATH.to_string())
    } else {
        None
    }
}

/// Check if the current process is running as effective root (euid == 0).
#[cfg(unix)]
pub fn is_root() -> bool {
    extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() == 0 }
}

#[cfg(not(unix))]
pub fn is_root() -> bool {
    false
}

/// Build a `Command` that prepends `sudo -n` when running as non-root.
pub fn privileged_command(program: &str, args: &[&str]) -> Command {
    if is_root() {
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd
    } else {
        let mut cmd = Command::new("sudo");
        cmd.arg("-n").arg(program).args(args);
        cmd
    }
}

/// Set restrictive Unix permissions (`0600` for files, `0700` for directories).
pub fn set_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                .with_context(|| format!("setting mode {:o} on {}", mode, path.display()))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// Ensure a directory exists with `0700` permissions.
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("creating private directory {}", dir.display()))?;
    set_mode(dir, 0o700)?;
    Ok(())
}

/// RAII cleanup guard for transient TPM context files inside `vault_dir`.
struct TempFileGuard(Vec<PathBuf>);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        for path in &self.0 {
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn run_tpm2_cmd(program: &str, args: &[&str], stdin_bytes: Option<&[u8]>) -> Result<Vec<u8>> {
    debug!(program, ?args, "executing tpm2-tools command");
    let mut cmd = privileged_command(program, args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawning `{program}` (ensure tpm2-tools is installed)"))?;

    if let Some(secret) = stdin_bytes {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(secret)
                .with_context(|| format!("writing stdin to `{program}`"))?;
        }
    }

    let output = child
        .wait_with_output()
        .with_context(|| format!("waiting for `{program}`"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!(
            "`{}` failed with status {}: {}",
            program,
            output.status,
            stderr.trim()
        ));
    }

    Ok(output.stdout)
}

/// Seal a 32-byte secret directly into the hardware TPM 2.0 via stdin.
/// Plaintext secret is never written to disk.
/// Produces `<vault_dir>/<pub_name>` and `<vault_dir>/<priv_name>` with `0600` permissions.
pub fn seal_secret_to_tpm2(
    vault_dir: &Path,
    secret: &[u8],
    pub_name: &str,
    priv_name: &str,
) -> Result<(PathBuf, PathBuf)> {
    if !is_tpm2_present() {
        return Err(anyhow!(
            "TPM 2.0 device {} is not present on this host",
            TPM2_DEVICE_PATH
        ));
    }
    ensure_private_dir(vault_dir)?;

    let _tpm_lock = TPM2_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    flush_tpm2_transient();
    let _flush_guard = TpmFlushGuard;

    let primary_ctx = vault_dir.join("primary.ctx");
    let pub_path = vault_dir.join(pub_name);
    let priv_path = vault_dir.join(priv_name);
    let _cleanup = TempFileGuard(vec![primary_ctx.clone()]);

    let primary_str = primary_ctx.to_string_lossy().to_string();
    let pub_str = pub_path.to_string_lossy().to_string();
    let priv_str = priv_path.to_string_lossy().to_string();

    // 1. Create primary object under owner hierarchy
    run_tpm2_cmd(
        "tpm2_createprimary",
        &["-C", "o", "-g", "sha256", "-G", "rsa", "-c", &primary_str],
        None,
    )?;
    set_mode(&primary_ctx, 0o600)?;
    flush_tpm2_transient();

    // 2. Seal secret piped directly via stdin (-i -)
    run_tpm2_cmd(
        "tpm2_create",
        &[
            "-C",
            &primary_str,
            "-g",
            "sha256",
            "-i",
            "-",
            "-u",
            &pub_str,
            "-r",
            &priv_str,
        ],
        Some(secret),
    )?;

    set_mode(&pub_path, 0o600)?;
    set_mode(&priv_path, 0o600)?;

    info!(
        pub_file = %pub_path.display(),
        priv_file = %priv_path.display(),
        "sealed secret to hardware TPM 2.0"
    );

    Ok((pub_path, priv_path))
}

/// Unseal a secret from hardware TPM 2.0 using `tpm2_createprimary` + `tpm2_load` + `tpm2_unseal`.
/// Returns raw secret bytes wrapped in `Zeroizing<Vec<u8>>` without writing plaintext to disk.
pub fn unseal_secret_from_tpm2(
    vault_dir: &Path,
    pub_name: &str,
    priv_name: &str,
) -> Result<Zeroizing<Vec<u8>>> {
    if !is_tpm2_present() {
        return Err(anyhow!(
            "TPM 2.0 device {} is not present on this host",
            TPM2_DEVICE_PATH
        ));
    }

    let pub_path = vault_dir.join(pub_name);
    let priv_path = vault_dir.join(priv_name);
    if !pub_path.exists() || !priv_path.exists() {
        return Err(anyhow!(
            "TPM 2.0 sealed key blobs missing in {} (expected {} and {})",
            vault_dir.display(),
            pub_name,
            priv_name
        ));
    }

    let _tpm_lock = TPM2_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    flush_tpm2_transient();
    let _flush_guard = TpmFlushGuard;

    let primary_ctx = vault_dir.join("primary.ctx");
    let vmk_ctx = vault_dir.join("vmk.ctx");
    let _cleanup = TempFileGuard(vec![primary_ctx.clone(), vmk_ctx.clone()]);

    let primary_str = primary_ctx.to_string_lossy().to_string();
    let pub_str = pub_path.to_string_lossy().to_string();
    let priv_str = priv_path.to_string_lossy().to_string();
    let vmk_ctx_str = vmk_ctx.to_string_lossy().to_string();

    // 1. Recreate deterministic owner primary context
    run_tpm2_cmd(
        "tpm2_createprimary",
        &["-C", "o", "-g", "sha256", "-G", "rsa", "-c", &primary_str],
        None,
    )?;
    set_mode(&primary_ctx, 0o600)?;
    flush_tpm2_transient();

    // 2. Load sealed object
    run_tpm2_cmd(
        "tpm2_load",
        &[
            "-C",
            &primary_str,
            "-u",
            &pub_str,
            "-r",
            &priv_str,
            "-c",
            &vmk_ctx_str,
        ],
        None,
    )?;
    set_mode(&vmk_ctx, 0o600)?;
    flush_tpm2_transient();

    // 3. Unseal directly into memory via stdout
    let raw = run_tpm2_cmd("tpm2_unseal", &["-c", &vmk_ctx_str], None)?;
    Ok(Zeroizing::new(raw))
}
