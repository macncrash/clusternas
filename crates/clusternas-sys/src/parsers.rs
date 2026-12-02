use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use clusternas_core::{
    BootGeliStatus, DiskInfo, DiskMediaType, DiskRole, NetworkInterface, PartitionInfo,
    SmartHealth, UsbTokenDevice, UsbTokenKind, ZfsDataset, ZfsPool, ZfsSnapshot, ZfsVdev,
};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Parse FreeBSD `geom disk list` output into base `DiskInfo` entries.
pub fn parse_geom_disk_list(output: &str) -> Vec<DiskInfo> {
    let mut disks = Vec::new();
    let mut current_name: Option<String> = None;
    let mut mediasize: u64 = 0;
    let mut sectorsize: u32 = 512;
    let mut descr = String::new();
    let mut ident = String::new();
    let mut rotation_rate_opt: Option<u32> = None;

    let flush = |disks: &mut Vec<DiskInfo>,
                 name: &mut Option<String>,
                 mediasize: &mut u64,
                 sectorsize: &mut u32,
                 descr: &mut String,
                 ident: &mut String,
                 rot: &mut Option<u32>| {
        if let Some(dev) = name.take() {
            let media_type = classify_media_type(&dev, *rot);
            let role = if dev == "nda1" {
                DiskRole::Boot
            } else {
                DiskRole::Available
            };
            disks.push(DiskInfo {
                device: dev,
                descr: std::mem::take(descr),
                serial: std::mem::take(ident),
                mediasize_bytes: *mediasize,
                sectorsize: *sectorsize,
                rotation_rate: rot.unwrap_or(0),
                media_type,
                role,
                pool: None,
                partitions: Vec::new(),
                smart: None,
            });
            *mediasize = 0;
            *sectorsize = 512;
            *rot = None;
        }
    };

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if let Some(rest) = line.strip_prefix("Geom name:") {
            flush(
                &mut disks,
                &mut current_name,
                &mut mediasize,
                &mut sectorsize,
                &mut descr,
                &mut ident,
                &mut rotation_rate_opt,
            );
            let dev = rest.trim().to_string();
            if !dev.is_empty() {
                current_name = Some(dev);
            }
            continue;
        }
        if current_name.is_none() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Mediasize:") {
            if let Some(bytes_tok) = rest.split_whitespace().next() {
                if let Ok(v) = bytes_tok.parse::<u64>() {
                    mediasize = v;
                }
            }
        } else if let Some(rest) = line.strip_prefix("Sectorsize:") {
            if let Some(tok) = rest.split_whitespace().next() {
                if let Ok(v) = tok.parse::<u32>() {
                    sectorsize = v;
                }
            }
        } else if let Some(rest) = line.strip_prefix("descr:") {
            descr = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("ident:") {
            ident = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("rotationrate:") {
            let val = rest.trim();
            if let Ok(rpm) = val.parse::<u32>() {
                rotation_rate_opt = Some(rpm);
            } else {
                rotation_rate_opt = None;
            }
        }
    }

    flush(
        &mut disks,
        &mut current_name,
        &mut mediasize,
        &mut sectorsize,
        &mut descr,
        &mut ident,
        &mut rotation_rate_opt,
    );

    disks
}

pub fn classify_media_type(device: &str, rotation_rate: Option<u32>) -> DiskMediaType {
    if device.starts_with("nda") || device.starts_with("nvd") {
        DiskMediaType::Nvme
    } else if device.starts_with("da") {
        DiskMediaType::Usb
    } else if rotation_rate == Some(0) {
        DiskMediaType::Ssd
    } else {
        DiskMediaType::Hdd
    }
}

/// Parse FreeBSD `gpart show -p` output into a map from base disk name to its partitions.
/// Optionally accepts `sector_sizes` (device -> bytes/sector, default 512) and `glabel_map`
/// (component e.g. `nda1p4` -> label e.g. `gpt/zfs0`).
pub fn parse_gpart_show(
    output: &str,
    sector_sizes: &HashMap<String, u32>,
    glabel_by_component: &HashMap<String, String>,
) -> HashMap<String, Vec<PartitionInfo>> {
    let mut map: HashMap<String, Vec<PartitionInfo>> = HashMap::new();
    let mut current_geom: Option<String> = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("=>") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            // => <start> <size_sectors> <geom> <scheme> (<human>)
            if parts.len() >= 4 {
                let geom = parts[2].to_string();
                map.entry(geom.clone()).or_default();
                current_geom = Some(geom);
            } else {
                current_geom = None;
            }
            continue;
        }

        let Some(ref geom) = current_geom else {
            continue;
        };
        if trimmed.contains("- free -") {
            continue;
        }

        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        // <start> <size_sectors> <part_name> <part_type> [attrs...] (<human>)
        if parts.len() < 4 {
            continue;
        }
        let Ok(sectors) = parts[1].parse::<u64>() else {
            continue;
        };
        let part_name = parts[2];
        let part_type = parts[3].to_string();
        let sector_size = sector_sizes.get(geom).copied().unwrap_or(512) as u64;
        let entry_list = map.entry(geom.clone()).or_default();
        let index = extract_partition_index(part_name).unwrap_or((entry_list.len() + 1) as u32);
        let label = glabel_by_component.get(part_name).cloned();

        entry_list.push(PartitionInfo {
            index,
            part_type,
            label,
            size_bytes: sectors.saturating_mul(sector_size),
        });
    }

    map
}

fn extract_partition_index(part_name: &str) -> Option<u32> {
    static PART_RE: OnceLock<Regex> = OnceLock::new();
    let re = PART_RE.get_or_init(|| Regex::new(r"[ps]([0-9]+)[a-z]?$").expect("valid part regex"));
    re.captures(part_name)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u32>().ok())
}

/// Parse FreeBSD `glabel status` output.
/// Returns a Vec of `(label_name, component)` pairs (e.g. `("gpt/zfs0", "nda1p4")`).
pub fn parse_glabel_status(output: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Name") {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() >= 3 {
            // Name  Status  Components
            entries.push((cols[0].to_string(), cols[2].to_string()));
        }
    }
    entries
}

/// Extract the underlying whole-disk device name from a FreeBSD provider/vdev path.
/// Examples:
/// - `/dev/nda1p4.eli` -> `Some("nda1")`
/// - `/dev/ada0p1` -> `Some("ada0")`
/// - `/dev/ada0` -> `Some("ada0")`
/// - `da0s1` -> `Some("da0")`
/// - `gpt/zfs0` (via glabel lookup) -> `Some("nda1")`
pub fn base_disk_name(
    raw: &str,
    glabel_by_label: &HashMap<String, String>,
) -> Option<String> {
    let mut s = raw.trim().strip_prefix("/dev/").unwrap_or(raw.trim());
    // Strip common GEOM suffixes
    for suffix in [".eli", ".nop", ".journal"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped;
        }
    }

    // Resolve glabel paths like gpt/zfs0 or diskid/DISK-...
    let resolved_owned;
    if let Some(comp) = glabel_by_label.get(s) {
        resolved_owned = comp.clone();
        s = resolved_owned.as_str();
        for suffix in [".eli", ".nop", ".journal"] {
            if let Some(stripped) = s.strip_suffix(suffix) {
                s = stripped;
            }
        }
    }

    static BASE_RE: OnceLock<Regex> = OnceLock::new();
    let re = BASE_RE.get_or_init(|| {
        Regex::new(r"^([a-z]{2,6}[0-9]{1,3})(?:[ps][0-9]+[a-z]?)?$").expect("valid base disk regex")
    });
    re.captures(s)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Parse `smartctl -j -a /dev/<dev>` JSON output for both NVMe and SATA/SAS devices.
pub fn parse_smartctl_json(json_str: &str) -> Result<SmartHealth> {
    let v: Value = serde_json::from_str(json_str)
        .map_err(|e| anyhow!("failed to parse smartctl JSON: {e}"))?;

    let nvme = v.get("nvme_smart_health_information_log");
    let ata_table = v
        .get("ata_smart_attributes")
        .and_then(|a| a.get("table"))
        .and_then(|t| t.as_array());

    // Ensure the JSON actually contains SMART/device health info rather than a pure error stub
    let has_smart_data = v.get("smart_status").is_some()
        || nvme.is_some()
        || ata_table.is_some()
        || v.get("temperature").is_some()
        || v.get("model_name").is_some();
    if !has_smart_data {
        return Err(anyhow!("smartctl JSON contained no health information"));
    }

    let passed = v
        .get("smart_status")
        .and_then(|s| s.get("passed"))
        .and_then(|b| b.as_bool())
        .or_else(|| {
            nvme.and_then(|n| n.get("critical_warning"))
                .and_then(|w| w.as_u64())
                .map(|w| w == 0)
        })
        .unwrap_or(false);

    let model = v
        .get("model_name")
        .or_else(|| v.get("scsi_model_name"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let firmware = v
        .get("firmware_version")
        .or_else(|| v.get("scsi_revision"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut temperature_c = v
        .get("temperature")
        .and_then(|t| t.get("current"))
        .and_then(|n| n.as_i64())
        .map(|n| n as i32)
        .or_else(|| {
            nvme.and_then(|n| n.get("temperature"))
                .and_then(|t| t.as_i64())
                .map(|n| n as i32)
        });

    let mut power_on_hours = v
        .get("power_on_time")
        .and_then(|p| p.get("hours"))
        .and_then(|h| h.as_u64())
        .or_else(|| {
            nvme.and_then(|n| n.get("power_on_hours"))
                .and_then(|h| h.as_u64())
        });

    let mut reallocated_sectors: Option<u64> = nvme
        .and_then(|n| n.get("media_errors"))
        .and_then(|m| m.as_u64());
    let mut pending_sectors: Option<u64> = None;
    let mut wear_pct: Option<u32> = nvme
        .and_then(|n| n.get("percentage_used"))
        .and_then(|p| p.as_u64())
        .map(|p| p.min(100) as u32);

    if let Some(table) = ata_table {
        for attr in table {
            let id = attr.get("id").and_then(|i| i.as_u64()).unwrap_or(0);
            let raw_val = attr
                .get("raw")
                .and_then(|r| r.get("value"))
                .and_then(|n| n.as_u64());
            let raw_str = attr
                .get("raw")
                .and_then(|r| r.get("string"))
                .and_then(|s| s.as_str());
            let norm_val = attr.get("value").and_then(|n| n.as_u64());

            match id {
                5 => {
                    // Reallocated_Sector_Ct
                    if let Some(rv) = raw_val {
                        reallocated_sectors = Some(rv);
                    }
                }
                9 => {
                    // Power_On_Hours
                    if power_on_hours.is_none() {
                        power_on_hours = parse_leading_u64(raw_str)
                            .or_else(|| raw_val.map(|v| v & 0xffff_ffff));
                    }
                }
                190 | 194 => {
                    // Airflow_Temperature_Cel / Temperature_Celsius
                    if temperature_c.is_none() {
                        temperature_c = parse_leading_u64(raw_str)
                            .map(|v| v as i32)
                            .or_else(|| raw_val.map(|v| (v & 0xff) as i32));
                    }
                }
                197 => {
                    // Current_Pending_Sector
                    if let Some(rv) = raw_val {
                        pending_sectors = Some(rv);
                    }
                }
                177 | 202 | 231 | 233 => {
                    // Wear_Leveling_Count / Percent_Lifetime_Remain / SSD_Life_Left / Media_Wearout_Indicator
                    if wear_pct.is_none() {
                        if let Some(nv) = norm_val {
                            if nv <= 100 {
                                wear_pct = Some((100 - nv) as u32);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut summary_parts = vec![if passed { "PASSED" } else { "FAILED" }.to_string()];
    if let Some(t) = temperature_c {
        summary_parts.push(format!("{t}°C"));
    }
    if let Some(h) = power_on_hours {
        summary_parts.push(format!("{h}h"));
    }
    if let Some(w) = wear_pct {
        summary_parts.push(format!("wear={w}%"));
    }
    if let Some(r) = reallocated_sectors {
        summary_parts.push(format!("realloc={r}"));
    }
    if let Some(p) = pending_sectors {
        summary_parts.push(format!("pending={p}"));
    }

    Ok(SmartHealth {
        passed,
        temperature_c,
        power_on_hours,
        reallocated_sectors,
        pending_sectors,
        wear_pct,
        model,
        firmware,
        raw_summary: summary_parts.join(" | "),
    })
}

fn parse_leading_u64(s: Option<&str>) -> Option<u64> {
    let text = s?.trim();
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u64>().ok()
    }
}

/// Summary row from `zpool list -Hp -o name,size,alloc,free,frag,cap,dedup,health`.
#[derive(Debug, Clone)]
pub struct ZpoolListRow {
    pub name: String,
    pub size_bytes: u64,
    pub alloc_bytes: u64,
    pub free_bytes: u64,
    pub frag_pct: u32,
    pub cap_pct: u32,
    pub dedup: String,
    pub health: String,
}

pub fn parse_zpool_list(output: &str) -> Vec<ZpoolListRow> {
    let mut rows = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() < 8 {
            continue;
        }
        let parse_pct = |s: &str| -> u32 {
            s.trim().trim_end_matches('%').parse::<u32>().unwrap_or(0)
        };
        let dedup_raw = cols[6].trim();
        let dedup = if dedup_raw.ends_with('x') || dedup_raw == "-" {
            dedup_raw.to_string()
        } else {
            format!("{dedup_raw}x")
        };

        rows.push(ZpoolListRow {
            name: cols[0].trim().to_string(),
            size_bytes: cols[1].trim().parse::<u64>().unwrap_or(0),
            alloc_bytes: cols[2].trim().parse::<u64>().unwrap_or(0),
            free_bytes: cols[3].trim().parse::<u64>().unwrap_or(0),
            frag_pct: parse_pct(cols[4]),
            cap_pct: parse_pct(cols[5]),
            dedup,
            health: cols[7].trim().to_string(),
        });
    }
    rows
}

/// Parsed status block from `zpool status -p`.
#[derive(Debug, Clone)]
pub struct ZpoolStatusEntry {
    pub name: String,
    pub state: String,
    pub scan_summary: Option<String>,
    pub vdevs: Vec<ZfsVdev>,
}

pub fn parse_zpool_status(output: &str) -> HashMap<String, ZpoolStatusEntry> {
    let mut result = HashMap::new();
    let mut current_pool: Option<String> = None;
    let mut current_state = String::new();
    let mut current_scan = String::new();
    let mut in_scan = false;
    let mut in_config = false;
    let mut config_lines: Vec<String> = Vec::new();

    let flush = |result: &mut HashMap<String, ZpoolStatusEntry>,
                 pool: &mut Option<String>,
                 state: &mut String,
                 scan: &mut String,
                 cfg_lines: &mut Vec<String>| {
        if let Some(name) = pool.take() {
            let vdevs = parse_vdev_tree(&name, cfg_lines);
            let scan_summary = {
                let s = scan.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            };
            result.insert(
                name.clone(),
                ZpoolStatusEntry {
                    name,
                    state: std::mem::take(state),
                    scan_summary,
                    vdevs,
                },
            );
            scan.clear();
            cfg_lines.clear();
        }
    };

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();

        if let Some(rest) = trimmed.strip_prefix("pool:") {
            flush(
                &mut result,
                &mut current_pool,
                &mut current_state,
                &mut current_scan,
                &mut config_lines,
            );
            current_pool = Some(rest.trim().to_string());
            in_scan = false;
            in_config = false;
            continue;
        }
        if current_pool.is_none() {
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("state:") {
            current_state = rest.trim().to_string();
            in_scan = false;
            in_config = false;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("scan:") {
            current_scan = rest.trim().to_string();
            in_scan = true;
            in_config = false;
            continue;
        }
        if trimmed.starts_with("config:") {
            in_scan = false;
            in_config = true;
            continue;
        }
        if trimmed.starts_with("errors:")
            || trimmed.starts_with("status:")
            || trimmed.starts_with("action:")
            || trimmed.starts_with("see:")
            || trimmed.starts_with("remove:")
        {
            in_scan = false;
            in_config = false;
            continue;
        }

        if in_scan && !trimmed.is_empty() {
            if !current_scan.is_empty() {
                current_scan.push(' ');
            }
            current_scan.push_str(trimmed);
        } else if in_config {
            if trimmed.is_empty() {
                continue;
            }
            // Skip header row "NAME STATE READ WRITE CKSUM"
            let first_tok = trimmed.split_whitespace().next().unwrap_or("");
            if first_tok == "NAME" {
                continue;
            }
            config_lines.push(raw_line.to_string());
        }
    }

    flush(
        &mut result,
        &mut current_pool,
        &mut current_state,
        &mut current_scan,
        &mut config_lines,
    );

    result
}

fn expand_indent(line: &str) -> usize {
    let mut cols = 0usize;
    for ch in line.chars() {
        match ch {
            '\t' => cols += 8,
            ' ' => cols += 1,
            _ => break,
        }
    }
    cols
}

fn classify_vdev_type(name: &str, pool_name: &str) -> String {
    if name == pool_name {
        return "root".to_string();
    }
    let lower = name.to_ascii_lowercase();
    if lower == "logs" || lower == "cache" || lower == "spares" || lower == "special" || lower == "dedup" {
        return lower;
    }
    if lower.starts_with("raidz3") {
        "raidz3".to_string()
    } else if lower.starts_with("raidz2") {
        "raidz2".to_string()
    } else if lower.starts_with("raidz1") || lower.starts_with("raidz") {
        "raidz1".to_string()
    } else if lower.starts_with("mirror") {
        "mirror".to_string()
    } else if lower.starts_with("draid") {
        "draid".to_string()
    } else {
        "disk".to_string()
    }
}

fn parse_error_count(tok: &str) -> u64 {
    let s = tok.trim();
    if let Ok(v) = s.parse::<u64>() {
        return v;
    }
    // Handle abbreviated counts like 1.2K or 3M
    if let Some(num) = s.strip_suffix('K').and_then(|n| n.parse::<f64>().ok()) {
        return (num * 1_000.0) as u64;
    }
    if let Some(num) = s.strip_suffix('M').and_then(|n| n.parse::<f64>().ok()) {
        return (num * 1_000_000.0) as u64;
    }
    0
}

fn parse_vdev_tree(pool_name: &str, lines: &[String]) -> Vec<ZfsVdev> {
    let mut stack: Vec<(usize, ZfsVdev)> = Vec::new();
    let mut roots: Vec<ZfsVdev> = Vec::new();

    for line in lines {
        let indent = expand_indent(line);
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.is_empty() {
            continue;
        }
        let name = cols[0].to_string();
        let vdev_type = classify_vdev_type(&name, pool_name);
        let state = cols.get(1).copied().unwrap_or("ONLINE").to_string();
        let read_errors = cols.get(2).map(|s| parse_error_count(s)).unwrap_or(0);
        let write_errors = cols.get(3).map(|s| parse_error_count(s)).unwrap_or(0);
        let cksum_errors = cols.get(4).map(|s| parse_error_count(s)).unwrap_or(0);

        let node = ZfsVdev {
            name,
            vdev_type,
            state,
            read_errors,
            write_errors,
            cksum_errors,
            children: Vec::new(),
        };

        while let Some((top_indent, _)) = stack.last() {
            if *top_indent >= indent {
                let (_, completed) = stack.pop().unwrap();
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(completed);
                } else {
                    roots.push(completed);
                }
            } else {
                break;
            }
        }
        stack.push((indent, node));
    }

    while let Some((_, completed)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(completed);
        } else {
            roots.push(completed);
        }
    }

    roots
}

/// Extract `(base_disk_name, is_cache_or_log)` pairs for every leaf disk vdev in a vdev tree.
pub fn extract_vdev_base_devices(
    vdevs: &[ZfsVdev],
    glabel_by_label: &HashMap<String, String>,
) -> Vec<(String, bool)> {
    fn walk(
        nodes: &[ZfsVdev],
        in_aux: bool,
        glabel_by_label: &HashMap<String, String>,
        out: &mut Vec<(String, bool)>,
    ) {
        for node in nodes {
            let aux = in_aux || matches!(node.vdev_type.as_str(), "cache" | "logs" | "special" | "dedup");
            if node.children.is_empty() && node.vdev_type == "disk" {
                if let Some(base) = base_disk_name(&node.name, glabel_by_label) {
                    out.push((base, aux));
                }
            } else {
                walk(&node.children, aux, glabel_by_label, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(vdevs, false, glabel_by_label, &mut out);
    out
}

/// Parse `zfs list -Hp -o name,used,avail,refer,mountpoint,compression,quota,encryption,keystatus,keylocation,mounted`.
pub fn parse_zfs_list_datasets(output: &str) -> Vec<ZfsDataset> {
    let mut datasets = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() < 11 {
            continue;
        }
        let quota_raw = cols[6].trim();
        let quota = if quota_raw.is_empty() || quota_raw == "0" || quota_raw == "none" || quota_raw == "-" {
            None
        } else {
            Some(quota_raw.to_string())
        };

        datasets.push(ZfsDataset {
            name: cols[0].trim().to_string(),
            used_bytes: cols[1].trim().parse::<u64>().unwrap_or(0),
            avail_bytes: cols[2].trim().parse::<u64>().unwrap_or(0),
            refer_bytes: cols[3].trim().parse::<u64>().unwrap_or(0),
            mountpoint: cols[4].trim().to_string(),
            compression: cols[5].trim().to_string(),
            quota,
            encryption: cols[7].trim().to_string(),
            key_status: cols[8].trim().to_string(),
            key_location: cols[9].trim().to_string(),
            mounted: cols[10].trim().eq_ignore_ascii_case("yes"),
        });
    }
    datasets
}

/// Combine `zpool list`, `zpool status`, and `zfs list` parsed results into `Vec<ZfsPool>`.
pub fn assemble_zfs_pools(
    list_rows: Vec<ZpoolListRow>,
    status_map: HashMap<String, ZpoolStatusEntry>,
    all_datasets: Vec<ZfsDataset>,
) -> Vec<ZfsPool> {
    list_rows
        .into_iter()
        .map(|row| {
            let status = status_map.get(&row.name);
            let pool_prefix = format!("{}/", row.name);
            let datasets: Vec<ZfsDataset> = all_datasets
                .iter()
                .filter(|d| d.name == row.name || d.name.starts_with(&pool_prefix))
                .cloned()
                .collect();
            let root_ds = datasets.iter().find(|d| d.name == row.name);
            let encrypted = root_ds
                .map(|d| d.encryption != "off" && d.encryption != "-" && !d.encryption.is_empty())
                .unwrap_or(false);
            let key_status = if encrypted {
                root_ds.map(|d| d.key_status.clone())
            } else {
                None
            };

            ZfsPool {
                name: row.name,
                health: if row.health.is_empty() {
                    status.map(|s| s.state.clone()).unwrap_or_else(|| "UNKNOWN".into())
                } else {
                    row.health
                },
                size_bytes: row.size_bytes,
                alloc_bytes: row.alloc_bytes,
                free_bytes: row.free_bytes,
                frag_pct: row.frag_pct,
                cap_pct: row.cap_pct,
                dedup: row.dedup,
                encrypted,
                key_status,
                scan_summary: status.and_then(|s| s.scan_summary.clone()),
                vdevs: status.map(|s| s.vdevs.clone()).unwrap_or_default(),
                datasets,
            }
        })
        .collect()
}

/// Parse `zfs list -Hp -t snapshot -o name,used,refer,creation`.
pub fn parse_zfs_list_snapshots(output: &str) -> Vec<ZfsSnapshot> {
    let mut snaps = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        let full_name = cols[0].trim().to_string();
        let Some((dataset, snap_name)) = full_name.split_once('@') else {
            continue;
        };
        let creation_raw = cols[3].trim();
        let creation = if let Ok(ts) = creation_raw.parse::<i64>() {
            DateTime::<Utc>::from_timestamp(ts, 0)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| creation_raw.to_string())
        } else {
            creation_raw.to_string()
        };

        snaps.push(ZfsSnapshot {
            full_name: full_name.clone(),
            dataset: dataset.to_string(),
            snap_name: snap_name.to_string(),
            used_bytes: cols[1].trim().parse::<u64>().unwrap_or(0),
            refer_bytes: cols[2].trim().parse::<u64>().unwrap_or(0),
            creation,
        });
    }
    snaps
}

/// Parse FreeBSD `sysctl -n kern.boottime` (e.g. `{ sec = 1795000000, usec = 123456 } ...`).
pub fn parse_boottime_secs(output: &str) -> Option<u64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"sec\s*=\s*([0-9]+)").expect("valid boottime regex"));
    re.captures(output)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u64>().ok())
}

/// Parse FreeBSD `sysctl -n vm.loadavg` (e.g. `{ 0.42 0.38 0.35 }`).
pub fn parse_loadavg(output: &str) -> [f64; 3] {
    let cleaned = output.replace(['{', '}'], " ");
    let nums: Vec<f64> = cleaned
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok())
        .collect();
    [
        nums.first().copied().unwrap_or(0.0),
        nums.get(1).copied().unwrap_or(0.0),
        nums.get(2).copied().unwrap_or(0.0),
    ]
}

/// Parse FreeBSD `sysctl -n kern.cp_time` (5 space-separated counters: user, nice, sys, intr, idle).
pub fn parse_cp_time(output: &str) -> Option<[u64; 5]> {
    let nums: Vec<u64> = output
        .split_whitespace()
        .filter_map(|t| t.parse::<u64>().ok())
        .collect();
    if nums.len() >= 5 {
        Some([nums[0], nums[1], nums[2], nums[3], nums[4]])
    } else {
        None
    }
}

/// Compute CPU usage percentage from current `kern.cp_time` and optional previous sample.
pub fn compute_cpu_usage_pct(curr: [u64; 5], prev: Option<[u64; 5]>) -> f32 {
    let deltas = match prev {
        Some(p) => [
            curr[0].saturating_sub(p[0]),
            curr[1].saturating_sub(p[1]),
            curr[2].saturating_sub(p[2]),
            curr[3].saturating_sub(p[3]),
            curr[4].saturating_sub(p[4]),
        ],
        None => curr,
    };
    let busy = deltas[0] + deltas[1] + deltas[2] + deltas[3];
    let total = busy + deltas[4];
    if total == 0 {
        0.0
    } else {
        ((busy as f64 / total as f64) * 100.0) as f32
    }
}

/// Parse FreeBSD `ifconfig` output into `Vec<NetworkInterface>`.
pub fn parse_ifconfig(output: &str) -> Vec<NetworkInterface> {
    let mut interfaces = Vec::new();
    let mut current: Option<NetworkInterface> = None;
    let mut current_has_up_flag = false;

    for raw_line in output.lines() {
        let is_header = !raw_line.starts_with('\t')
            && !raw_line.starts_with(' ')
            && raw_line.contains(": flags=");

        if is_header {
            if let Some(mut iface) = current.take() {
                if iface.status.is_empty() {
                    iface.status = if current_has_up_flag {
                        "active".to_string()
                    } else {
                        "down".to_string()
                    };
                }
                interfaces.push(iface);
            }
            let (name, rest) = raw_line.split_once(':').unwrap_or((raw_line, ""));
            current_has_up_flag = rest.contains("<UP") || rest.contains(",UP");
            let mtu = rest
                .split_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
                .find(|w| w[0] == "mtu")
                .and_then(|w| w[1].parse::<u32>().ok())
                .unwrap_or(1500);

            current = Some(NetworkInterface {
                name: name.trim().to_string(),
                addresses: Vec::new(),
                status: String::new(),
                mtu,
                rx_bytes: 0,
                tx_bytes: 0,
                speed_mbps: None,
            });
            continue;
        }

        let Some(ref mut iface) = current else {
            continue;
        };
        let trimmed = raw_line.trim();
        if let Some(rest) = trimmed.strip_prefix("inet ") {
            if let Some(addr) = rest.split_whitespace().next() {
                iface.addresses.push(addr.to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("inet6 ") {
            if let Some(addr) = rest.split_whitespace().next() {
                iface.addresses.push(addr.to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("status:") {
            iface.status = rest.trim().to_string();
        } else if let Some(rest) = trimmed.strip_prefix("media:") {
            iface.speed_mbps = parse_media_speed_mbps(rest);
        }
    }

    if let Some(mut iface) = current.take() {
        if iface.status.is_empty() {
            iface.status = if current_has_up_flag {
                "active".to_string()
            } else {
                "down".to_string()
            };
        }
        interfaces.push(iface);
    }

    interfaces
}

fn parse_media_speed_mbps(media_line: &str) -> Option<u64> {
    let lower = media_line.to_ascii_lowercase();
    static SPEED_G: OnceLock<Regex> = OnceLock::new();
    let re_g = SPEED_G.get_or_init(|| Regex::new(r"([0-9]+)gbase").expect("valid gbase regex"));
    if let Some(caps) = re_g.captures(&lower) {
        if let Ok(g) = caps[1].parse::<u64>() {
            return Some(g * 1000);
        }
    }
    static SPEED_M: OnceLock<Regex> = OnceLock::new();
    let re_m = SPEED_M.get_or_init(|| Regex::new(r"([0-9]+)base").expect("valid base regex"));
    if let Some(caps) = re_m.captures(&lower) {
        if let Ok(m) = caps[1].parse::<u64>() {
            return Some(m);
        }
    }
    None
}

/// Parse FreeBSD `netstat -ibn` output into a map from interface name to `(rx_bytes, tx_bytes)`.
pub fn parse_netstat_ibn(output: &str) -> HashMap<String, (u64, u64)> {
    let mut stats = HashMap::new();
    let mut ibytes_from_right: Option<usize> = None;
    let mut obytes_from_right: Option<usize> = None;

    for raw_line in output.lines() {
        let cols: Vec<&str> = raw_line.split_whitespace().collect();
        if cols.is_empty() {
            continue;
        }
        if cols[0] == "Name" {
            let total = cols.len();
            for (idx, &col) in cols.iter().enumerate() {
                if col == "Ibytes" {
                    ibytes_from_right = Some(total - idx);
                } else if col == "Obytes" {
                    obytes_from_right = Some(total - idx);
                }
            }
            continue;
        }

        // Only link-layer aggregate rows contain `<Link#...>` in column 2
        if cols.len() < 8 || !cols.get(2).map(|c| c.starts_with("<Link#")).unwrap_or(false) {
            continue;
        }
        let name = cols[0].trim_end_matches('*').to_string();
        let ib_off = ibytes_from_right.unwrap_or(5);
        let ob_off = obytes_from_right.unwrap_or(2);
        if cols.len() >= ib_off && cols.len() >= ob_off {
            let rx = cols[cols.len() - ib_off].parse::<u64>().unwrap_or(0);
            let tx = cols[cols.len() - ob_off].parse::<u64>().unwrap_or(0);
            stats.insert(name, (rx, tx));
        }
    }

    stats
}

/// Merge `netstat -ibn` byte counters into parsed `ifconfig` interfaces.
pub fn merge_interface_stats(
    interfaces: &mut [NetworkInterface],
    stats: &HashMap<String, (u64, u64)>,
) {
    for iface in interfaces {
        if let Some(&(rx, tx)) = stats.get(&iface.name) {
            iface.rx_bytes = rx;
            iface.tx_bytes = tx;
        }
    }
}

/// Intermediate USB device entry parsed from `usbconfig dump_device_desc`.
#[derive(Debug, Clone)]
pub struct ParsedUsbDevice {
    pub ugen: String,
    pub vendor: String,
    pub product: String,
    pub vendor_id: String,
    pub product_id: String,
    pub serial: Option<String>,
    pub device_class: String,
}

/// Parse FreeBSD `usbconfig dump_device_desc` output, skipping root hubs.
pub fn parse_usbconfig_dump(output: &str) -> Vec<ParsedUsbDevice> {
    let mut devices = Vec::new();
    let mut current: Option<ParsedUsbDevice> = None;

    let flush = |devices: &mut Vec<ParsedUsbDevice>, cur: &mut Option<ParsedUsbDevice>| {
        if let Some(dev) = cur.take() {
            let is_hub = dev.device_class.contains("0x0009")
                || dev.device_class.contains("HUB")
                || dev.product.to_ascii_lowercase().contains("root hub");
            if !is_hub {
                devices.push(dev);
            }
        }
    };

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !raw_line.starts_with(' ') && !raw_line.starts_with('\t') && trimmed.starts_with("ugen") {
            flush(&mut devices, &mut current);
            if let Some((ugen, rest)) = trimmed.split_once(':') {
                let header_name = extract_angle_bracket(rest).unwrap_or_default();
                current = Some(ParsedUsbDevice {
                    ugen: ugen.trim().to_string(),
                    vendor: String::new(),
                    product: header_name,
                    vendor_id: String::new(),
                    product_id: String::new(),
                    serial: None,
                    device_class: String::new(),
                });
            }
            continue;
        }

        let Some(ref mut dev) = current else {
            continue;
        };

        if let Some(val) = trimmed.strip_prefix("bDeviceClass =") {
            dev.device_class = val.trim().to_string();
        } else if let Some(val) = trimmed.strip_prefix("idVendor =") {
            dev.vendor_id = val.split_whitespace().next().unwrap_or("").to_string();
        } else if let Some(val) = trimmed.strip_prefix("idProduct =") {
            dev.product_id = val.split_whitespace().next().unwrap_or("").to_string();
        } else if let Some(val) = trimmed.strip_prefix("iManufacturer =") {
            if let Some(s) = extract_angle_bracket(val) {
                if s != "no string" && !s.is_empty() {
                    dev.vendor = s;
                }
            }
        } else if let Some(val) = trimmed.strip_prefix("iProduct =") {
            if let Some(s) = extract_angle_bracket(val) {
                if s != "no string" && !s.is_empty() {
                    dev.product = s;
                }
            }
        } else if let Some(val) = trimmed.strip_prefix("iSerialNumber =") {
            if let Some(s) = extract_angle_bracket(val) {
                if s != "no string" && !s.is_empty() {
                    dev.serial = Some(s);
                }
            }
        }
    }

    flush(&mut devices, &mut current);
    devices
}

fn extract_angle_bracket(s: &str) -> Option<String> {
    let start = s.find('<')?;
    let end = s[start + 1..].find('>')?;
    Some(s[start + 1..start + 1 + end].trim().to_string())
}

const KNOWN_FIDO_PIV_VENDORS: &[&str] = &[
    "0x1050", // Yubico
    "0x20a0", // Nitrokey
    "0x0483", // STMicroelectronics (SoloKeys v1)
    "0x1209", // pid.codes (SoloKeys / OnlyKey / OpenSK)
    "0x096e", // Feitian
    "0x2581", // Plug-up
    "0x1fc9", // NXP / GoTrust
    "0x311f", // TrustKey
    "0x2ccf", // HyperFIDO
];

/// Combine parsed `usbconfig` entries with `da*` block devices and `glabel status`
/// to classify FIDO2/PIV tokens vs MassStorageKey USB tokens and detect enrollment.
pub fn enrich_usb_tokens(
    usb_devices: Vec<ParsedUsbDevice>,
    disks: &[DiskInfo],
    glabels: &[(String, String)],
) -> Vec<UsbTokenDevice> {
    let usb_disks: Vec<&DiskInfo> = disks
        .iter()
        .filter(|d| d.media_type == DiskMediaType::Usb || d.device.starts_with("da"))
        .collect();

    usb_devices
        .into_iter()
        .map(|u| {
            let vid_lower = u.vendor_id.to_ascii_lowercase();
            let prod_lower = u.product.to_ascii_lowercase();
            let is_fido_vendor = KNOWN_FIDO_PIV_VENDORS.contains(&vid_lower.as_str());
            let is_fido_product = prod_lower.contains("yubikey")
                || prod_lower.contains("fido")
                || prod_lower.contains("nitrokey")
                || prod_lower.contains("solokey")
                || prod_lower.contains("onlykey")
                || prod_lower.contains("u2f")
                || prod_lower.contains("ccid")
                || prod_lower.contains("smartcard")
                || prod_lower.contains("security key");

            // Try to correlate with a `/dev/da*` disk by serial or product/vendor description
            let matched_disk = usb_disks.iter().find(|d| {
                if let Some(ref ser) = u.serial {
                    if !ser.is_empty()
                        && !d.serial.is_empty()
                        && d.serial.eq_ignore_ascii_case(ser)
                    {
                        return true;
                    }
                }
                if !u.product.is_empty()
                    && d.descr
                        .to_ascii_lowercase()
                        .contains(&u.product.to_ascii_lowercase())
                {
                    return true;
                }
                false
            });

            let block_device = matched_disk.map(|d| d.device.clone());
            let label = block_device.as_ref().and_then(|dev| {
                // Prefer any CLUSTERNAS_KEY label if multiple exist on the device
                let matching: Vec<&String> = glabels
                    .iter()
                    .filter(|(_, comp)| {
                        comp == dev
                            || comp.starts_with(&format!("{dev}p"))
                            || comp.starts_with(&format!("{dev}s"))
                    })
                    .map(|(lbl, _)| lbl)
                    .collect();
                matching
                    .iter()
                    .find(|l| l.to_ascii_uppercase().contains("CLUSTERNAS_KEY"))
                    .or_else(|| matching.first())
                    .map(|l| (*l).clone())
            });

            let enrolled = label
                .as_deref()
                .map(|l| l.to_ascii_uppercase().contains("CLUSTERNAS_KEY"))
                .unwrap_or(false);

            let token_kind = if is_fido_vendor || is_fido_product {
                UsbTokenKind::Fido2OrPiv
            } else if block_device.is_some() {
                UsbTokenKind::MassStorageKey
            } else {
                UsbTokenKind::OtherUsb
            };

            UsbTokenDevice {
                ugen: u.ugen,
                vendor: if u.vendor.is_empty() {
                    "Unknown".to_string()
                } else {
                    u.vendor
                },
                product: if u.product.is_empty() {
                    "USB Device".to_string()
                } else {
                    u.product
                },
                vendor_id: u.vendor_id,
                product_id: u.product_id,
                block_device,
                token_kind,
                enrolled,
                label,
            }
        })
        .collect()
}

/// Parse FreeBSD `geli list` output to find the boot GELI provider (`BOOT` or `GELIBOOT` flag).
pub fn parse_geli_list(output: &str) -> BootGeliStatus {
    struct GeliBlock {
        provider: String,
        algorithm: Option<String>,
        key_length: Option<u32>,
        flags: Vec<String>,
    }

    let mut blocks: Vec<GeliBlock> = Vec::new();
    let mut current: Option<GeliBlock> = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if let Some(rest) = trimmed.strip_prefix("Geom name:") {
            if let Some(b) = current.take() {
                blocks.push(b);
            }
            current = Some(GeliBlock {
                provider: rest.trim().to_string(),
                algorithm: None,
                key_length: None,
                flags: Vec::new(),
            });
            continue;
        }
        let Some(ref mut blk) = current else {
            continue;
        };
        if let Some(rest) = trimmed.strip_prefix("EncryptionAlgorithm:") {
            blk.algorithm = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("KeyLength:") {
            blk.key_length = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = trimmed.strip_prefix("Flags:") {
            blk.flags = rest
                .split(',')
                .map(|f| f.trim().to_string())
                .filter(|f| !f.is_empty() && f != "NONE")
                .collect();
        }
    }
    if let Some(b) = current.take() {
        blocks.push(b);
    }

    if let Some(boot) = blocks.into_iter().find(|b| {
        b.flags
            .iter()
            .any(|f| f.eq_ignore_ascii_case("BOOT") || f.eq_ignore_ascii_case("GELIBOOT"))
    }) {
        let notes = format!(
            "Active GELI boot provider {} ({} {}-bit).",
            boot.provider,
            boot.algorithm.as_deref().unwrap_or("unknown"),
            boot.key_length.unwrap_or(0)
        );
        BootGeliStatus {
            provider: Some(boot.provider),
            algorithm: boot.algorithm,
            key_length: boot.key_length,
            flags: boot.flags,
            usb_boot_key_enrolled: false,
            backup_metadata_path: None,
            notes,
        }
    } else {
        BootGeliStatus {
            provider: None,
            algorithm: None,
            key_length: None,
            flags: Vec::new(),
            usb_boot_key_enrolled: false,
            backup_metadata_path: None,
            notes: "No GELI boot encryption provider detected.".to_string(),
        }
    }
}
