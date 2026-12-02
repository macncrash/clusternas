use crate::parsers::{
    assemble_zfs_pools, compute_cpu_usage_pct, enrich_usb_tokens, extract_vdev_base_devices,
    merge_interface_stats, parse_boottime_secs, parse_cp_time, parse_geli_list,
    parse_geom_disk_list, parse_glabel_status, parse_gpart_show, parse_ifconfig, parse_loadavg,
    parse_netstat_ibn, parse_smartctl_json, parse_usbconfig_dump, parse_zfs_list_datasets,
    parse_zfs_list_snapshots, parse_zpool_list, parse_zpool_status,
};
use crate::validation::{
    ensure_disk_wipe_allowed, ensure_not_zroot_dataset, ensure_not_zroot_pool,
    is_protected_boot_disk, validate_compression, validate_dataset_name, validate_device_name,
    validate_mountpoint, validate_pool_name, validate_quota, validate_raw_key, validate_recordsize,
    validate_service_action, validate_service_name, validate_smart_mode,
    validate_snapshot_full_name, validate_snapshot_name,
};
use crate::SystemBackend;
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use chrono::Utc;
use clusternas_core::{
    BootGeliStatus, ClusterConfig, CreateDatasetRequest, CreatePoolRequest, DetectedAgent,
    DiskInfo, DiskMediaType, DiskRole, ProtocolStatus, ServiceState, SystemTelemetry,
    UsbTokenDevice, ZfsDataset, ZfsPool, ZfsSnapshot,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::task::JoinSet;
use tracing::{debug, warn};

const ZFS_DATASET_FIELDS: &str =
    "name,used,avail,refer,mountpoint,compression,quota,encryption,keystatus,keylocation,mounted";
const ZPOOL_LIST_FIELDS: &str = "name,size,alloc,free,frag,cap,dedup,health";

#[derive(Debug)]
struct CmdOut {
    code: i32,
    stdout: String,
    stderr: String,
}

impl CmdOut {
    fn success(&self) -> bool {
        self.code == 0
    }
}

/// Real FreeBSD 16 system backend executing native ZFS/GEOM/GELI/SMART/sysctl/rc tools.
pub struct FreeBsdBackend {
    use_sudo: bool,
    last_cp_time: Mutex<Option<[u64; 5]>>,
}

impl Default for FreeBsdBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FreeBsdBackend {
    /// Create a new `FreeBsdBackend`, automatically enabling `sudo -n` when not running as root.
    pub fn new() -> Self {
        let is_root = detect_is_root();
        debug!(is_root, use_sudo = !is_root, "initialized FreeBsdBackend");
        Self {
            use_sudo: !is_root,
            last_cp_time: Mutex::new(None),
        }
    }

    pub fn with_sudo(use_sudo: bool) -> Self {
        Self {
            use_sudo,
            last_cp_time: Mutex::new(None),
        }
    }

    pub fn uses_sudo(&self) -> bool {
        self.use_sudo
    }

    fn build_command(&self, privileged: bool, program: &str, args: &[&str]) -> Command {
        if privileged && self.use_sudo {
            let mut cmd = Command::new("sudo");
            cmd.arg("-n").arg(program).args(args);
            cmd
        } else {
            let mut cmd = Command::new(program);
            cmd.args(args);
            cmd
        }
    }

    async fn run(&self, privileged: bool, program: &str, args: &[&str]) -> Result<CmdOut> {
        debug!(privileged, program, ?args, "executing system command");
        let output = self
            .build_command(privileged, program, args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .with_context(|| format!("failed to spawn '{}'", program))?;

        Ok(CmdOut {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    async fn run_checked(&self, privileged: bool, program: &str, args: &[&str]) -> Result<String> {
        let out = self.run(privileged, program, args).await?;
        if !out.success() {
            bail!(
                "command '{} {}' failed (exit {}): {}",
                program,
                args.join(" "),
                out.code,
                out.stderr.trim()
            );
        }
        Ok(out.stdout)
    }

    /// Execute a command piping `stdin_bytes` directly to stdin (never logged or written to disk).
    async fn run_with_stdin(
        &self,
        privileged: bool,
        program: &str,
        args: &[&str],
        stdin_bytes: &[u8],
    ) -> Result<CmdOut> {
        debug!(
            privileged,
            program,
            ?args,
            stdin_len = stdin_bytes.len(),
            "executing command with piped stdin"
        );
        let mut child = self
            .build_command(privileged, program, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("failed to spawn '{}'", program))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(stdin_bytes)
                .await
                .with_context(|| format!("failed to write stdin to '{}'", program))?;
            stdin.flush().await.ok();
            // Drop stdin immediately so the child observes EOF after receiving the raw key bytes.
        }

        let output = child
            .wait_with_output()
            .await
            .with_context(|| format!("failed waiting for '{}'", program))?;

        Ok(CmdOut {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    async fn collect_protected_pool_disks(&self) -> Result<HashSet<String>> {
        let mut protected = HashSet::new();
        protected.insert("nda1".to_string());

        let glabel_out = self
            .run(false, "glabel", &["status"])
            .await
            .map(|o| o.stdout)
            .unwrap_or_default();
        let glabels = parse_glabel_status(&glabel_out);
        let glabel_by_label: HashMap<String, String> = glabels.into_iter().collect();

        let status_out = self
            .run(false, "zpool", &["status", "-p"])
            .await
            .map(|o| o.stdout)
            .unwrap_or_default();
        let status_map = parse_zpool_status(&status_out);
        for entry in status_map.values() {
            for (disk, _) in extract_vdev_base_devices(&entry.vdevs, &glabel_by_label) {
                protected.insert(disk);
            }
        }
        Ok(protected)
    }

    async fn sysrc_is_enabled(&self, var: &str) -> bool {
        match self.run(false, "sysrc", &["-n", var]).await {
            Ok(out) if out.success() => out.stdout.trim().eq_ignore_ascii_case("YES"),
            _ => false,
        }
    }

    async fn service_is_running(&self, service: &str) -> bool {
        match self.run(false, "service", &[service, "onestatus"]).await {
            Ok(out) => out.success(),
            Err(_) => false,
        }
    }

    async fn pgrep_running(&self, process_name: &str) -> bool {
        match self.run(false, "pgrep", &["-x", process_name]).await {
            Ok(out) => out.success(),
            Err(_) => false,
        }
    }
}

fn detect_is_root() -> bool {
    if let Ok(output) = std::process::Command::new("id").arg("-u").output() {
        if output.status.success() {
            if let Ok(uid) = String::from_utf8_lossy(&output.stdout).trim().parse::<u32>() {
                return uid == 0;
            }
        }
    }
    std::env::var("USER").map(|u| u == "root").unwrap_or(false)
}

fn find_binary_on_path(binary: &str) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(binary);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let extra_dirs = [
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/sbin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/sbin"),
    ];
    for dir in &extra_dirs {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        for sub in [".local/bin", "bin", ".cargo/bin"] {
            let candidate = Path::new(&home).join(sub).join(binary);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

async fn probe_binary_version(path: &Path) -> Option<String> {
    let fut = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    let output = tokio::time::timeout(Duration::from_secs(3), fut)
        .await
        .ok()?
        .ok()?;
    let combined = if !output.stdout.is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    combined
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|s| s.to_string())
}

#[async_trait]
impl SystemBackend for FreeBsdBackend {
    async fn telemetry(&self) -> Result<SystemTelemetry> {
        let keys = [
            "kern.hostname",
            "kern.osrelease",
            "hw.model",
            "hw.ncpu",
            "hw.physmem",
            "hw.pagesize",
            "vm.stats.vm.v_active_count",
            "vm.stats.vm.v_wire_count",
            "vm.stats.vm.v_laundry_count",
            "vm.stats.vm.v_free_count",
            "vm.stats.vm.v_inactive_count",
            "kstat.zfs.misc.arcstats.size",
            "kern.boottime",
            "vm.loadavg",
            "kern.cp_time",
        ];
        let mut sysctl_args = vec!["-i"];
        sysctl_args.extend_from_slice(&keys);

        let (sysctl_res, ifconfig_res, netstat_res) = tokio::join!(
            self.run(false, "sysctl", &sysctl_args),
            self.run(false, "ifconfig", &[]),
            self.run(false, "netstat", &["-ibn"]),
        );

        let mut kv: HashMap<String, String> = HashMap::new();
        if let Ok(out) = sysctl_res {
            for line in out.stdout.lines() {
                if let Some((k, v)) = line.split_once(": ") {
                    kv.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }

        let get_u64 = |k: &str| -> u64 {
            kv.get(k)
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(0)
        };

        let hostname = kv
            .get("kern.hostname")
            .cloned()
            .unwrap_or_else(|| "freebsd".to_string());
        let os_version = kv
            .get("kern.osrelease")
            .cloned()
            .unwrap_or_else(|| "FreeBSD".to_string());
        let cpu_model = kv
            .get("hw.model")
            .cloned()
            .unwrap_or_else(|| "Unknown CPU".to_string());
        let cpu_cores = get_u64("hw.ncpu") as u32;
        let mem_total_bytes = get_u64("hw.physmem");
        let pagesize = get_u64("hw.pagesize").max(4096);
        let active = get_u64("vm.stats.vm.v_active_count");
        let wire = get_u64("vm.stats.vm.v_wire_count");
        let laundry = get_u64("vm.stats.vm.v_laundry_count");
        let free = get_u64("vm.stats.vm.v_free_count");
        let inactive = get_u64("vm.stats.vm.v_inactive_count");

        let mem_used_bytes = if active + wire + laundry > 0 {
            (active + wire + laundry)
                .saturating_mul(pagesize)
                .min(mem_total_bytes)
        } else {
            mem_total_bytes.saturating_sub((free + inactive).saturating_mul(pagesize))
        };
        let mem_arc_bytes = get_u64("kstat.zfs.misc.arcstats.size");

        let now = Utc::now();
        let uptime_seconds = kv
            .get("kern.boottime")
            .and_then(|s| parse_boottime_secs(s))
            .map(|boot| (now.timestamp().max(0) as u64).saturating_sub(boot))
            .unwrap_or(0);

        let load_avg = kv
            .get("vm.loadavg")
            .map(|s| parse_loadavg(s))
            .unwrap_or([0.0, 0.0, 0.0]);

        let cpu_usage_pct = kv
            .get("kern.cp_time")
            .and_then(|s| parse_cp_time(s))
            .map(|curr| {
                let mut guard = self.last_cp_time.lock().unwrap_or_else(|e| e.into_inner());
                let pct = compute_cpu_usage_pct(curr, *guard);
                *guard = Some(curr);
                pct
            })
            .unwrap_or(0.0);

        let mut interfaces = ifconfig_res
            .map(|o| parse_ifconfig(&o.stdout))
            .unwrap_or_default();
        if let Ok(ns) = netstat_res {
            let stats = parse_netstat_ibn(&ns.stdout);
            merge_interface_stats(&mut interfaces, &stats);
        }

        Ok(SystemTelemetry {
            hostname,
            os_version,
            uptime_seconds,
            cpu_model,
            cpu_cores,
            cpu_usage_pct,
            load_avg,
            mem_total_bytes,
            mem_used_bytes,
            mem_arc_bytes,
            interfaces,
            collected_at: now,
        })
    }

    async fn list_disks(&self) -> Result<Vec<DiskInfo>> {
        let (geom_out, gpart_out, glabel_out, zpool_status_out) = tokio::join!(
            self.run_checked(false, "geom", &["disk", "list"]),
            self.run(false, "gpart", &["show", "-p"]),
            self.run(false, "glabel", &["status"]),
            self.run(false, "zpool", &["status", "-p"]),
        );

        let mut disks = parse_geom_disk_list(&geom_out?);
        let glabels = parse_glabel_status(&glabel_out.map(|o| o.stdout).unwrap_or_default());

        let glabel_by_label: HashMap<String, String> = glabels.iter().cloned().collect();
        let glabel_by_component: HashMap<String, String> = glabels
            .iter()
            .map(|(lbl, comp)| (comp.clone(), lbl.clone()))
            .collect();

        let sector_sizes: HashMap<String, u32> = disks
            .iter()
            .map(|d| (d.device.clone(), d.sectorsize))
            .collect();

        let mut part_map = parse_gpart_show(
            &gpart_out.map(|o| o.stdout).unwrap_or_default(),
            &sector_sizes,
            &glabel_by_component,
        );

        let status_map =
            parse_zpool_status(&zpool_status_out.map(|o| o.stdout).unwrap_or_default());
        let mut pool_membership: HashMap<String, (String, bool)> = HashMap::new();
        for (pool_name, entry) in &status_map {
            for (disk_name, is_aux) in extract_vdev_base_devices(&entry.vdevs, &glabel_by_label) {
                pool_membership.insert(disk_name, (pool_name.clone(), is_aux));
            }
        }

        for disk in &mut disks {
            if let Some(parts) = part_map.remove(&disk.device) {
                disk.partitions = parts;
            }
            if let Some((pool_name, is_aux)) = pool_membership.get(&disk.device) {
                disk.pool = Some(pool_name.clone());
                disk.role = if pool_name == "zroot" || is_protected_boot_disk(&disk.device) {
                    DiskRole::Boot
                } else if *is_aux {
                    DiskRole::CacheOrLog
                } else {
                    DiskRole::PoolMember
                };
            } else if is_protected_boot_disk(&disk.device) {
                disk.role = DiskRole::Boot;
            } else if disk.media_type == DiskMediaType::Usb
                && glabels.iter().any(|(lbl, comp)| {
                    (comp == &disk.device || comp.starts_with(&format!("{}p", disk.device)))
                        && lbl.to_ascii_uppercase().contains("CLUSTERNAS_KEY")
                })
            {
                disk.role = DiskRole::HardwareToken;
            } else {
                disk.role = DiskRole::Available;
            }
        }

        // Probe SMART concurrently for all non-USB disks (smartctl can still work on SATA/NVMe)
        let use_sudo = self.use_sudo;
        let mut join_set = JoinSet::new();
        for (idx, disk) in disks.iter().enumerate() {
            if disk.media_type == DiskMediaType::Usb {
                continue;
            }
            // FreeBSD `smartctl` queries NVMe namespaces via `/dev/nvmeN` rather than `/dev/ndaN`.
            let dev_path = if let Some(idx_str) = disk.device.strip_prefix("nda") {
                format!("/dev/nvme{idx_str}")
            } else {
                format!("/dev/{}", disk.device)
            };
            join_set.spawn(async move {
                let mut cmd = if use_sudo {
                    let mut c = Command::new("sudo");
                    c.arg("-n").arg("smartctl");
                    c
                } else {
                    Command::new("smartctl")
                };
                let out = cmd
                    .args(["-j", "-a", &dev_path])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .output()
                    .await;
                let parsed = match out {
                    Ok(o) => {
                        let stdout = String::from_utf8_lossy(&o.stdout);
                        // Ignore non-zero smartctl exit bits as long as valid JSON health is returned
                        parse_smartctl_json(&stdout).ok()
                    }
                    Err(_) => None,
                };
                (idx, parsed)
            });
        }

        while let Some(res) = join_set.join_next().await {
            if let Ok((idx, smart)) = res {
                if let Some(disk) = disks.get_mut(idx) {
                    disk.smart = smart;
                }
            }
        }

        Ok(disks)
    }

    async fn wipe_disk(&self, device: &str) -> Result<String> {
        let protected = self.collect_protected_pool_disks().await?;
        let clean = ensure_disk_wipe_allowed(device, &protected)?;
        let dev_path = format!("/dev/{clean}");

        let mut notes = Vec::new();

        // 1. Clear any residual ZFS labels (best-effort)
        match self.run(true, "zpool", &["labelclear", "-f", &dev_path]).await {
            Ok(out) if out.success() => notes.push("cleared ZFS labels".to_string()),
            _ => notes.push("no ZFS labels to clear".to_string()),
        }

        // 2. Destroy any GPT/MBR partition table (best-effort)
        match self.run(true, "gpart", &["destroy", "-F", &clean]).await {
            Ok(out) if out.success() => notes.push("destroyed partition table".to_string()),
            _ => notes.push("no partition table to destroy".to_string()),
        }

        // 3. Zero first 16 MiB
        let of_arg = format!("of={dev_path}");
        self.run_checked(
            true,
            "dd",
            &["if=/dev/zero", &of_arg, "bs=1m", "count=16"],
        )
        .await
        .with_context(|| format!("failed zeroing header of {dev_path}"))?;
        notes.push("zeroed first 16 MiB".to_string());

        Ok(format!("Wiped {dev_path}: {}", notes.join("; ")))
    }

    async fn run_smart_test(&self, device: &str, mode: &str) -> Result<String> {
        let clean = validate_device_name(device)?;
        let valid_mode = validate_smart_mode(mode)?;
        let dev_path = format!("/dev/{clean}");

        let out = self
            .run(true, "smartctl", &["-t", valid_mode, &dev_path])
            .await?;
        // smartctl bits 0 & 1 indicate CLI parse or device open failure
        if out.code < 0 || (out.code & 0x03) != 0 {
            bail!(
                "smartctl -t {} {} failed (exit {}): {}",
                valid_mode,
                dev_path,
                out.code,
                out.stderr.trim()
            );
        }
        let msg = if out.stdout.trim().is_empty() {
            format!("Started {valid_mode} SMART self-test on {dev_path}")
        } else {
            out.stdout.trim().to_string()
        };
        Ok(msg)
    }

    async fn list_pools(&self) -> Result<Vec<ZfsPool>> {
        let (list_res, status_res, ds_res) = tokio::join!(
            self.run(false, "zpool", &["list", "-Hp", "-o", ZPOOL_LIST_FIELDS]),
            self.run(false, "zpool", &["status", "-p"]),
            self.run(false, "zfs", &["list", "-Hp", "-o", ZFS_DATASET_FIELDS]),
        );

        let list_out = list_res?;
        if !list_out.success() {
            if list_out.stderr.contains("no pools available") {
                return Ok(Vec::new());
            }
            bail!("zpool list failed: {}", list_out.stderr.trim());
        }

        let rows = parse_zpool_list(&list_out.stdout);
        let status_map = status_res
            .map(|o| parse_zpool_status(&o.stdout))
            .unwrap_or_default();
        let datasets = ds_res
            .map(|o| parse_zfs_list_datasets(&o.stdout))
            .unwrap_or_default();

        Ok(assemble_zfs_pools(rows, status_map, datasets))
    }

    async fn create_pool(
        &self,
        req: &CreatePoolRequest,
        raw_key: Option<&[u8]>,
    ) -> Result<ZfsPool> {
        ensure_not_zroot_pool(&req.name)?;
        if req.disks.is_empty() {
            bail!("at least one data disk is required to create a ZFS pool");
        }
        let ashift = req.ashift.unwrap_or(12);
        if !(9..=16).contains(&ashift) {
            bail!("invalid ashift {}: must be between 9 and 16", ashift);
        }
        let compression = req.compression.as_deref().unwrap_or("lz4");
        validate_compression(compression)?;
        if let Some(key) = raw_key {
            validate_raw_key(key)?;
        }

        let protected = self.collect_protected_pool_disks().await?;
        let mut data_disks = Vec::with_capacity(req.disks.len());
        for d in &req.disks {
            data_disks.push(ensure_disk_wipe_allowed(d, &protected)?);
        }
        let mut cache_disks = Vec::with_capacity(req.cache_disks.len());
        for d in &req.cache_disks {
            cache_disks.push(ensure_disk_wipe_allowed(d, &protected)?);
        }
        let mut log_disks = Vec::with_capacity(req.log_disks.len());
        for d in &req.log_disks {
            log_disks.push(ensure_disk_wipe_allowed(d, &protected)?);
        }

        if req.wipe_disks {
            for d in data_disks
                .iter()
                .chain(cache_disks.iter())
                .chain(log_disks.iter())
            {
                self.wipe_disk(d).await?;
            }
        }

        let mut args: Vec<String> = vec!["create".to_string()];
        if req.force {
            args.push("-f".to_string());
        }
        args.push("-o".to_string());
        args.push(format!("ashift={ashift}"));
        args.push("-O".to_string());
        args.push("atime=off".to_string());
        args.push("-O".to_string());
        args.push(format!("compression={compression}"));

        if raw_key.is_some() {
            args.push("-O".to_string());
            args.push("encryption=aes-256-gcm".to_string());
            args.push("-O".to_string());
            args.push("keyformat=raw".to_string());
            args.push("-O".to_string());
            args.push("keylocation=prompt".to_string());
        }

        args.push(req.name.clone());
        if let Some(kw) = req.topology.zpool_keyword() {
            args.push(kw.to_string());
        }
        for d in &data_disks {
            args.push(format!("/dev/{d}"));
        }
        if !cache_disks.is_empty() {
            args.push("cache".to_string());
            for d in &cache_disks {
                args.push(format!("/dev/{d}"));
            }
        }
        if !log_disks.is_empty() {
            args.push("log".to_string());
            for d in &log_disks {
                args.push(format!("/dev/{d}"));
            }
        }

        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = if let Some(key) = raw_key {
            self.run_with_stdin(true, "zpool", &arg_refs, key).await?
        } else {
            self.run(true, "zpool", &arg_refs).await?
        };
        if !out.success() {
            bail!(
                "zpool create '{}' failed (exit {}): {}",
                req.name,
                out.code,
                out.stderr.trim()
            );
        }

        let pools = self.list_pools().await?;
        pools
            .into_iter()
            .find(|p| p.name == req.name)
            .ok_or_else(|| anyhow!("pool '{}' was created but not found in zpool list", req.name))
    }

    async fn destroy_pool(&self, name: &str) -> Result<()> {
        ensure_not_zroot_pool(name)?;
        self.run_checked(true, "zpool", &["destroy", name]).await?;
        Ok(())
    }

    async fn scrub_pool(&self, name: &str) -> Result<()> {
        validate_pool_name(name)?;
        self.run_checked(true, "zpool", &["scrub", name]).await?;
        Ok(())
    }

    async fn create_dataset(
        &self,
        req: &CreateDatasetRequest,
        raw_key: Option<&[u8]>,
    ) -> Result<ZfsDataset> {
        validate_dataset_name(&req.name)?;
        if let Some(key) = raw_key {
            validate_raw_key(key)?;
        }

        let mut args: Vec<String> = vec!["create".to_string(), "-p".to_string()];
        if let Some(ref c) = req.compression {
            validate_compression(c)?;
            args.push("-o".to_string());
            args.push(format!("compression={c}"));
        }
        if let Some(ref q) = req.quota {
            validate_quota(q)?;
            args.push("-o".to_string());
            args.push(format!("quota={q}"));
        }
        if let Some(ref r) = req.recordsize {
            validate_recordsize(r)?;
            args.push("-o".to_string());
            args.push(format!("recordsize={r}"));
        }
        if let Some(ref m) = req.mountpoint {
            validate_mountpoint(m)?;
            args.push("-o".to_string());
            args.push(format!("mountpoint={m}"));
        }
        if raw_key.is_some() {
            args.push("-o".to_string());
            args.push("encryption=aes-256-gcm".to_string());
            args.push("-o".to_string());
            args.push("keyformat=raw".to_string());
            args.push("-o".to_string());
            args.push("keylocation=prompt".to_string());
        }
        args.push(req.name.clone());

        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = if let Some(key) = raw_key {
            self.run_with_stdin(true, "zfs", &arg_refs, key).await?
        } else {
            self.run(true, "zfs", &arg_refs).await?
        };
        if !out.success() {
            bail!(
                "zfs create '{}' failed (exit {}): {}",
                req.name,
                out.code,
                out.stderr.trim()
            );
        }

        let listed = self
            .run_checked(
                false,
                "zfs",
                &["list", "-Hp", "-o", ZFS_DATASET_FIELDS, &req.name],
            )
            .await?;
        parse_zfs_list_datasets(&listed)
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("dataset '{}' created but not returned by zfs list", req.name))
    }

    async fn destroy_dataset(&self, name: &str) -> Result<()> {
        ensure_not_zroot_dataset(name)?;
        self.run_checked(true, "zfs", &["destroy", "-r", name])
            .await?;
        Ok(())
    }

    async fn list_snapshots(&self, dataset: Option<&str>) -> Result<Vec<ZfsSnapshot>> {
        let mut args = vec!["list", "-Hp", "-t", "snapshot", "-o", "name,used,refer,creation"];
        if let Some(ds) = dataset {
            validate_dataset_name(ds)?;
            args.push("-r");
            args.push(ds);
        }
        let out = self.run(false, "zfs", &args).await?;
        if !out.success() {
            if out.stderr.contains("dataset does not exist") || out.stderr.contains("no datasets available") {
                return Ok(Vec::new());
            }
            bail!("zfs list snapshots failed: {}", out.stderr.trim());
        }
        Ok(parse_zfs_list_snapshots(&out.stdout))
    }

    async fn create_snapshot(&self, dataset: &str, snap_name: &str) -> Result<ZfsSnapshot> {
        validate_dataset_name(dataset)?;
        validate_snapshot_name(snap_name)?;
        let full = format!("{dataset}@{snap_name}");
        self.run_checked(true, "zfs", &["snapshot", &full]).await?;

        let out = self
            .run_checked(
                false,
                "zfs",
                &["list", "-Hp", "-t", "snapshot", "-o", "name,used,refer,creation", &full],
            )
            .await?;
        parse_zfs_list_snapshots(&out)
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("snapshot '{}' created but not returned by zfs list", full))
    }

    async fn rollback_snapshot(&self, full_name: &str) -> Result<()> {
        let _ = validate_snapshot_full_name(full_name)?;
        self.run_checked(true, "zfs", &["rollback", "-r", full_name])
            .await?;
        Ok(())
    }

    async fn destroy_snapshot(&self, full_name: &str) -> Result<()> {
        let _ = validate_snapshot_full_name(full_name)?;
        self.run_checked(true, "zfs", &["destroy", full_name])
            .await?;
        Ok(())
    }

    async fn load_zfs_key(&self, target: &str, raw_key: &[u8]) -> Result<()> {
        validate_dataset_name(target)?;
        validate_raw_key(raw_key)?;

        let out = self
            .run_with_stdin(true, "zfs", &["load-key", "-L", "prompt", target], raw_key)
            .await?;
        if !out.success() && !out.stderr.contains("Key already loaded") {
            bail!(
                "zfs load-key '{}' failed (exit {}): {}",
                target,
                out.code,
                out.stderr.trim()
            );
        }

        let mnt = self.run(true, "zfs", &["mount", target]).await?;
        if !mnt.success()
            && !mnt.stderr.contains("already mounted")
            && !mnt.stderr.contains("no mountpoint")
        {
            warn!(target, stderr = %mnt.stderr.trim(), "zfs mount target returned warning");
        }
        let mnt_all = self.run(true, "zfs", &["mount", "-a"]).await?;
        if !mnt_all.success() {
            warn!(stderr = %mnt_all.stderr.trim(), "zfs mount -a returned warning");
        }
        Ok(())
    }

    async fn unload_zfs_key(&self, target: &str) -> Result<()> {
        ensure_not_zroot_dataset(target)?;

        let umnt = self.run(true, "zfs", &["unmount", "-f", target]).await?;
        if !umnt.success() && !umnt.stderr.contains("not currently mounted") {
            bail!(
                "zfs unmount -f '{}' failed (exit {}): {}",
                target,
                umnt.code,
                umnt.stderr.trim()
            );
        }

        self.run_checked(true, "zfs", &["unload-key", target])
            .await?;
        Ok(())
    }

    async fn list_usb_devices(&self) -> Result<Vec<UsbTokenDevice>> {
        let (usb_res, geom_res, glabel_res) = tokio::join!(
            self.run(true, "usbconfig", &["dump_device_desc"]),
            self.run(false, "geom", &["disk", "list"]),
            self.run(false, "glabel", &["status"]),
        );

        let usb_out = usb_res?.stdout;
        let parsed_usb = parse_usbconfig_dump(&usb_out);
        let disks = geom_res
            .map(|o| parse_geom_disk_list(&o.stdout))
            .unwrap_or_default();
        let glabels = glabel_res
            .map(|o| parse_glabel_status(&o.stdout))
            .unwrap_or_default();

        Ok(enrich_usb_tokens(parsed_usb, &disks, &glabels))
    }

    async fn boot_geli_status(&self) -> Result<BootGeliStatus> {
        let out = self.run(true, "geli", &["list"]).await?;
        let mut status = parse_geli_list(&out.stdout);

        if let Some(ref provider) = status.provider {
            let backup_candidate = PathBuf::from(format!("/var/backups/{provider}"));
            if backup_candidate.exists() {
                status.backup_metadata_path = Some(backup_candidate.display().to_string());
            }
            if let Ok(loader_conf) = tokio::fs::read_to_string("/boot/loader.conf").await {
                let base_part = provider.strip_suffix(".eli").unwrap_or(provider);
                if loader_conf.contains(&format!("geli_{base_part}_keyfile")) {
                    status.usb_boot_key_enrolled = true;
                }
            }
        }

        Ok(status)
    }

    async fn protocol_status(&self, cfg: &ClusterConfig) -> Result<ProtocolStatus> {
        let rustfs_bin = if cfg.rustfs.binary_path.is_file() {
            Some(cfg.rustfs.binary_path.clone())
        } else {
            find_binary_on_path("rustfs")
        };
        let rustfs_installed = rustfs_bin.is_some();
        let rustfs_enabled = self.sysrc_is_enabled("rustfs_enable").await || cfg.rustfs.enabled;
        let rustfs_running =
            self.service_is_running("rustfs").await || self.pgrep_running("rustfs").await;
        let rustfs_version = match &rustfs_bin {
            Some(p) => probe_binary_version(p).await,
            None => None,
        };
        let rustfs_scheme = if cfg.rustfs.tls_enabled { "https" } else { "http" };
        let rustfs = ServiceState {
            name: "rustfs".to_string(),
            installed: rustfs_installed,
            enabled: rustfs_enabled,
            running: rustfs_running,
            endpoint: Some(format!(
                "{rustfs_scheme}://{}:{}",
                cfg.rustfs.bind_addr, cfg.rustfs.s3_port
            )),
            version: rustfs_version,
            details: if rustfs_installed {
                format!(
                    "Data dir {} (console :{})",
                    cfg.rustfs.data_dir.display(),
                    cfg.rustfs.console_port
                )
            } else {
                format!("Binary not found at {}", cfg.rustfs.binary_path.display())
            },
        };

        let webdav = ServiceState {
            name: "webdav".to_string(),
            installed: true,
            enabled: cfg.webdav.enabled,
            running: cfg.webdav.enabled,
            endpoint: Some(format!("http://{}:{}", cfg.webdav.bind_addr, cfg.webdav.port)),
            version: Some(env!("CARGO_PKG_VERSION").to_string()),
            details: format!("Built-in WebDAV ({} shares configured)", cfg.webdav.shares.len()),
        };

        let afs_bin = find_binary_on_path("afsd");
        let afs_installed = afs_bin.is_some() || Path::new("/usr/local/etc/rc.d/openafs").exists();
        let afs_enabled = self.sysrc_is_enabled("openafs_enable").await
            || self.sysrc_is_enabled("afsd_enable").await
            || cfg.afs.enabled;
        let afs_running =
            self.service_is_running("openafs").await || self.pgrep_running("afsd").await;
        let afs = ServiceState {
            name: "afs".to_string(),
            installed: afs_installed,
            enabled: afs_enabled,
            running: afs_running,
            endpoint: Some(format!("/afs/{}", cfg.afs.cell_name)),
            version: match &afs_bin {
                Some(p) => probe_binary_version(p).await,
                None => None,
            },
            details: cfg.afs.notes.clone(),
        };

        let (smb_rc, smb_svc, smb_proc) = tokio::join!(
            self.sysrc_is_enabled("samba_server_enable"),
            self.service_is_running("samba_server"),
            self.pgrep_running("smbd"),
        );
        let smb_disabled = !smb_rc && !smb_svc && !smb_proc;

        let (nfs_rc, mountd_rc, nfsv4_rc, nfs_svc, mountd_svc) = tokio::join!(
            self.sysrc_is_enabled("nfs_server_enable"),
            self.sysrc_is_enabled("mountd_enable"),
            self.sysrc_is_enabled("nfsv4_server_enable"),
            self.service_is_running("nfsd"),
            self.service_is_running("mountd"),
        );
        let nfs_disabled = !nfs_rc && !mountd_rc && !nfsv4_rc && !nfs_svc && !mountd_svc;

        Ok(ProtocolStatus {
            rustfs,
            webdav,
            afs,
            smb_disabled,
            nfs_disabled,
        })
    }

    async fn service_action(&self, service: &str, action: &str) -> Result<String> {
        validate_service_name(service)?;
        let valid_action = validate_service_action(action)?;
        let out = self.run(true, "service", &[service, valid_action]).await?;
        let combined = format!("{}\n{}", out.stdout.trim(), out.stderr.trim())
            .trim()
            .to_string();
        if !out.success() {
            bail!(
                "service {} {} failed (exit {}): {}",
                service,
                valid_action,
                out.code,
                combined
            );
        }
        Ok(if combined.is_empty() {
            format!("service {service} {valid_action}: ok")
        } else {
            combined
        })
    }

    async fn disable_legacy_protocols(&self) -> Result<Vec<String>> {
        let mut actions = Vec::new();
        let sysrc_vars = [
            "nfs_server_enable=NO",
            "mountd_enable=NO",
            "rpcbind_enable=NO",
            "nfsv4_server_enable=NO",
            "nfsuserd_enable=NO",
            "samba_server_enable=NO",
        ];

        for assignment in &sysrc_vars {
            let out = self.run(true, "sysrc", &[assignment]).await?;
            if out.success() {
                actions.push(format!("sysrc {assignment}: ok"));
            } else {
                actions.push(format!(
                    "sysrc {assignment}: warning ({})",
                    out.stderr.trim()
                ));
            }
        }

        let services = ["nfsd", "mountd", "rpcbind", "nfsuserd", "samba_server"];
        for svc in &services {
            match self.run(true, "service", &[svc, "onestop"]).await {
                Ok(out) if out.success() => actions.push(format!("service {svc} onestop: stopped")),
                Ok(out) => actions.push(format!(
                    "service {svc} onestop: skipped ({})",
                    out.stderr.trim()
                )),
                Err(e) => actions.push(format!("service {svc} onestop: skipped ({e})")),
            }
        }

        Ok(actions)
    }

    async fn detect_agents(&self) -> Result<Vec<DetectedAgent>> {
        let specs = [
            (
                "agy",
                "Antigravity CLI (agy)",
                "agy",
                "Install Antigravity CLI and ensure `agy` is on PATH",
            ),
            (
                "claude",
                "Claude Code",
                "claude",
                "npm install -g @anthropic-ai/claude-code",
            ),
            (
                "codex",
                "OpenAI Codex CLI",
                "codex",
                "npm install -g @openai/codex",
            ),
            (
                "opencode",
                "OpenCode",
                "opencode",
                "curl -fsSL https://opencode.ai/install | bash",
            ),
            ("ollama", "Ollama (Local LLM)", "ollama", "pkg install ollama"),
        ];

        let mut agents = Vec::with_capacity(specs.len());
        for (id, display_name, binary, install_hint) in specs {
            let found = find_binary_on_path(binary);
            let version = match &found {
                Some(path) => probe_binary_version(path).await,
                None => None,
            };
            agents.push(DetectedAgent {
                id: id.to_string(),
                display_name: display_name.to_string(),
                binary: binary.to_string(),
                installed: found.is_some(),
                version,
                install_hint: install_hint.to_string(),
            });
        }
        Ok(agents)
    }
}
