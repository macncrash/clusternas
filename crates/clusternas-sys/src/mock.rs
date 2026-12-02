use crate::validation::{
    ensure_not_zroot_dataset, ensure_not_zroot_pool, validate_dataset_name, validate_device_name,
    validate_pool_name, validate_smart_mode, validate_snapshot_full_name, validate_snapshot_name,
};
use crate::SystemBackend;
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use chrono::Utc;
use clusternas_core::{
    BootGeliStatus, ClusterConfig, CreateDatasetRequest, CreatePoolRequest, DetectedAgent,
    DiskInfo, DiskMediaType, DiskRole, NetworkInterface, PartitionInfo, ProtocolStatus,
    ServiceState, SmartHealth, SystemTelemetry, UsbTokenDevice, ZfsDataset, ZfsPool, ZfsSnapshot,
    ZfsVdev,
};
use std::sync::RwLock;

struct MockState {
    disks: Vec<DiskInfo>,
    pools: Vec<ZfsPool>,
    snapshots: Vec<ZfsSnapshot>,
    usb_devices: Vec<UsbTokenDevice>,
    smb_disabled: bool,
    nfs_disabled: bool,
    rustfs_running: bool,
}

pub struct MockBackend {
    state: RwLock<MockState>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockBackend {
    pub fn new() -> Self {
        let mut disks = vec![
            DiskInfo {
                device: "nda1".into(),
                descr: "AirDisk 128GB SSD".into(),
                serial: "MOCK-BOOT-001".into(),
                mediasize_bytes: 128_035_676_160,
                sectorsize: 512,
                rotation_rate: 0,
                media_type: DiskMediaType::Nvme,
                role: DiskRole::Boot,
                pool: Some("zroot".into()),
                partitions: vec![PartitionInfo {
                    index: 3,
                    part_type: "freebsd-zfs".into(),
                    label: Some("zroot".into()),
                    size_bytes: 123_466_674_176,
                }],
                smart: Some(SmartHealth {
                    passed: true,
                    temperature_c: Some(36),
                    power_on_hours: Some(240),
                    reallocated_sectors: Some(0),
                    pending_sectors: Some(0),
                    wear_pct: Some(1),
                    model: Some("AirDisk 128GB SSD".into()),
                    firmware: Some("SN15259".into()),
                    raw_summary: "PASSED".into(),
                }),
            },
            DiskInfo {
                device: "nda0".into(),
                descr: "WD_BLACK SN850X HS 1000GB".into(),
                serial: "MOCK-NVME-000".into(),
                mediasize_bytes: 1_000_204_886_016,
                sectorsize: 512,
                rotation_rate: 0,
                media_type: DiskMediaType::Nvme,
                role: DiskRole::Available,
                pool: None,
                partitions: vec![],
                smart: Some(SmartHealth {
                    passed: true,
                    temperature_c: Some(38),
                    power_on_hours: Some(112),
                    reallocated_sectors: Some(0),
                    pending_sectors: Some(0),
                    wear_pct: Some(0),
                    model: Some("WD_BLACK SN850X HS 1000GB".into()),
                    firmware: Some("620361WD".into()),
                    raw_summary: "PASSED".into(),
                }),
            },
        ];

        for i in 0..8 {
            disks.push(DiskInfo {
                device: format!("ada{i}"),
                descr: "ST24000NM000H-3KS103".into(),
                serial: format!("ZYD060B{i}"),
                mediasize_bytes: 24_000_277_250_048,
                sectorsize: 512,
                rotation_rate: 7200,
                media_type: DiskMediaType::Hdd,
                role: DiskRole::Available,
                pool: None,
                partitions: vec![],
                smart: Some(SmartHealth {
                    passed: true,
                    temperature_c: Some(33 + (i % 4) as i32),
                    power_on_hours: Some(180 + i as u64 * 12),
                    reallocated_sectors: Some(0),
                    pending_sectors: Some(0),
                    wear_pct: None,
                    model: Some("ST24000NM000H-3KS103".into()),
                    firmware: Some("SN05".into()),
                    raw_summary: "PASSED".into(),
                }),
            });
        }

        let pools = vec![ZfsPool {
            name: "zroot".into(),
            health: "ONLINE".into(),
            size_bytes: 122_406_567_936,
            alloc_bytes: 18_000_000_000,
            free_bytes: 104_406_567_936,
            frag_pct: 9,
            cap_pct: 14,
            dedup: "1.00x".into(),
            encrypted: false,
            key_status: None,
            scan_summary: None,
            vdevs: vec![ZfsVdev {
                name: "nda1p3.eli".into(),
                vdev_type: "disk".into(),
                state: "ONLINE".into(),
                read_errors: 0,
                write_errors: 0,
                cksum_errors: 0,
                children: vec![],
            }],
            datasets: vec![ZfsDataset {
                name: "zroot/ROOT/default".into(),
                used_bytes: 17_900_000_000,
                avail_bytes: 100_000_000_000,
                refer_bytes: 17_900_000_000,
                mountpoint: "/".into(),
                compression: "lz4".into(),
                quota: None,
                encryption: "off".into(),
                key_status: "none".into(),
                key_location: "none".into(),
                mounted: true,
            }],
        }];

        Self {
            state: RwLock::new(MockState {
                disks,
                pools,
                snapshots: vec![],
                usb_devices: vec![],
                smb_disabled: true,
                nfs_disabled: true,
                rustfs_running: true,
            }),
        }
    }
}

#[async_trait]
impl SystemBackend for MockBackend {
    async fn telemetry(&self) -> Result<SystemTelemetry> {
        Ok(SystemTelemetry {
            hostname: "vault-mock".into(),
            os_version: "FreeBSD 16.0-CURRENT".into(),
            uptime_seconds: 86_400,
            cpu_model: "Intel(R) Core(TM) 7 150U".into(),
            cpu_cores: 12,
            cpu_usage_pct: 6.4,
            load_avg: [0.32, 0.28, 0.21],
            mem_total_bytes: 8_251_297_792,
            mem_used_bytes: 3_120_000_000,
            mem_arc_bytes: 1_240_000_000,
            interfaces: vec![
                NetworkInterface {
                    name: "aq0".into(),
                    addresses: vec!["192.168.8.101/24".into()],
                    status: "active".into(),
                    mtu: 1500,
                    rx_bytes: 4_800_000_000,
                    tx_bytes: 2_200_000_000,
                    speed_mbps: Some(10_000),
                },
                NetworkInterface {
                    name: "aq1".into(),
                    addresses: vec!["192.168.49.101/24".into()],
                    status: "active".into(),
                    mtu: 1500,
                    rx_bytes: 950_000_000,
                    tx_bytes: 410_000_000,
                    speed_mbps: Some(10_000),
                },
            ],
            collected_at: Utc::now(),
        })
    }

    async fn list_disks(&self) -> Result<Vec<DiskInfo>> {
        Ok(self.state.read().unwrap().disks.clone())
    }

    async fn wipe_disk(&self, device: &str) -> Result<String> {
        let dev = validate_device_name(device)?;
        let mut st = self.state.write().unwrap();
        let disk = st
            .disks
            .iter_mut()
            .find(|d| d.device == dev)
            .ok_or_else(|| anyhow!("unknown disk {dev}"))?;
        if disk.role == DiskRole::Boot || disk.pool.is_some() {
            bail!("refusing to wipe active or boot disk {dev}");
        }
        disk.partitions.clear();
        Ok(format!("Wiped /dev/{dev} (mock)"))
    }

    async fn run_smart_test(&self, device: &str, mode: &str) -> Result<String> {
        let dev = validate_device_name(device)?;
        let m = validate_smart_mode(mode)?;
        Ok(format!("Started {m} SMART self-test on /dev/{dev} (mock)"))
    }

    async fn list_pools(&self) -> Result<Vec<ZfsPool>> {
        Ok(self.state.read().unwrap().pools.clone())
    }

    async fn create_pool(
        &self,
        req: &CreatePoolRequest,
        raw_key: Option<&[u8]>,
    ) -> Result<ZfsPool> {
        ensure_not_zroot_pool(&req.name)?;
        validate_pool_name(&req.name)?;
        if req.disks.is_empty() {
            bail!("at least one disk is required");
        }
        let mut st = self.state.write().unwrap();
        if st.pools.iter().any(|p| p.name == req.name) {
            bail!("pool {} already exists", req.name);
        }
        let mut total = 0u64;
        let mut children = Vec::new();
        for dname in &req.disks {
            let disk = st
                .disks
                .iter_mut()
                .find(|d| d.device == *dname)
                .ok_or_else(|| anyhow!("disk {dname} not found"))?;
            if disk.role == DiskRole::Boot || disk.pool.is_some() {
                bail!("disk {dname} is already in use");
            }
            disk.pool = Some(req.name.clone());
            disk.role = DiskRole::PoolMember;
            total += disk.mediasize_bytes;
            children.push(ZfsVdev {
                name: dname.clone(),
                vdev_type: "disk".into(),
                state: "ONLINE".into(),
                read_errors: 0,
                write_errors: 0,
                cksum_errors: 0,
                children: vec![],
            });
        }
        let encrypted = raw_key.is_some() || req.encrypt_with_token;
        let pool = ZfsPool {
            name: req.name.clone(),
            health: "ONLINE".into(),
            size_bytes: total,
            alloc_bytes: 4_194_304,
            free_bytes: total.saturating_sub(4_194_304),
            frag_pct: 0,
            cap_pct: 0,
            dedup: "1.00x".into(),
            encrypted,
            key_status: if encrypted {
                Some("available".into())
            } else {
                None
            },
            scan_summary: None,
            vdevs: vec![ZfsVdev {
                name: req
                    .topology
                    .zpool_keyword()
                    .unwrap_or("stripe")
                    .to_string(),
                vdev_type: req
                    .topology
                    .zpool_keyword()
                    .unwrap_or("stripe")
                    .to_string(),
                state: "ONLINE".into(),
                read_errors: 0,
                write_errors: 0,
                cksum_errors: 0,
                children,
            }],
            datasets: vec![ZfsDataset {
                name: req.name.clone(),
                used_bytes: 4_194_304,
                avail_bytes: total.saturating_sub(4_194_304),
                refer_bytes: 204_800,
                mountpoint: format!("/{}", req.name),
                compression: req.compression.clone().unwrap_or_else(|| "lz4".into()),
                quota: None,
                encryption: if encrypted { "aes-256-gcm" } else { "off" }.into(),
                key_status: if encrypted { "available" } else { "none" }.into(),
                key_location: if encrypted { "prompt" } else { "none" }.into(),
                mounted: true,
            }],
        };
        st.pools.push(pool.clone());
        Ok(pool)
    }

    async fn destroy_pool(&self, name: &str) -> Result<()> {
        ensure_not_zroot_pool(name)?;
        let mut st = self.state.write().unwrap();
        st.pools.retain(|p| p.name != name);
        for d in &mut st.disks {
            if d.pool.as_deref() == Some(name) {
                d.pool = None;
                d.role = DiskRole::Available;
            }
        }
        Ok(())
    }

    async fn scrub_pool(&self, name: &str) -> Result<()> {
        validate_pool_name(name)?;
        let mut st = self.state.write().unwrap();
        let pool = st
            .pools
            .iter_mut()
            .find(|p| p.name == name)
            .ok_or_else(|| anyhow!("pool {name} not found"))?;
        pool.scan_summary = Some("scrub in progress (mock)".into());
        Ok(())
    }

    async fn create_dataset(
        &self,
        req: &CreateDatasetRequest,
        raw_key: Option<&[u8]>,
    ) -> Result<ZfsDataset> {
        ensure_not_zroot_dataset(&req.name)?;
        validate_dataset_name(&req.name)?;
        let pool_name = req.name.split('/').next().unwrap_or(&req.name);
        let mut st = self.state.write().unwrap();
        let pool = st
            .pools
            .iter_mut()
            .find(|p| p.name == pool_name)
            .ok_or_else(|| anyhow!("pool {pool_name} not found"))?;
        let encrypted = raw_key.is_some() || req.encrypt_with_token || pool.encrypted;
        let ds = ZfsDataset {
            name: req.name.clone(),
            used_bytes: 98_304,
            avail_bytes: pool.free_bytes,
            refer_bytes: 98_304,
            mountpoint: req
                .mountpoint
                .clone()
                .unwrap_or_else(|| format!("/{}", req.name)),
            compression: req.compression.clone().unwrap_or_else(|| "lz4".into()),
            quota: req.quota.clone(),
            encryption: if encrypted { "aes-256-gcm" } else { "off" }.into(),
            key_status: if encrypted { "available" } else { "none" }.into(),
            key_location: if encrypted { "prompt" } else { "none" }.into(),
            mounted: true,
        };
        pool.datasets.push(ds.clone());
        Ok(ds)
    }

    async fn destroy_dataset(&self, name: &str) -> Result<()> {
        ensure_not_zroot_dataset(name)?;
        let mut st = self.state.write().unwrap();
        for p in &mut st.pools {
            p.datasets.retain(|d| d.name != name);
        }
        Ok(())
    }

    async fn list_snapshots(&self, dataset: Option<&str>) -> Result<Vec<ZfsSnapshot>> {
        let st = self.state.read().unwrap();
        Ok(st
            .snapshots
            .iter()
            .filter(|s| dataset.map(|d| s.dataset == d).unwrap_or(true))
            .cloned()
            .collect())
    }

    async fn create_snapshot(&self, dataset: &str, snap_name: &str) -> Result<ZfsSnapshot> {
        validate_dataset_name(dataset)?;
        validate_snapshot_name(snap_name)?;
        let snap = ZfsSnapshot {
            full_name: format!("{dataset}@{snap_name}"),
            dataset: dataset.into(),
            snap_name: snap_name.into(),
            used_bytes: 0,
            refer_bytes: 98_304,
            creation: Utc::now().to_rfc3339(),
        };
        self.state.write().unwrap().snapshots.push(snap.clone());
        Ok(snap)
    }

    async fn rollback_snapshot(&self, full_name: &str) -> Result<()> {
        validate_snapshot_full_name(full_name)?;
        Ok(())
    }

    async fn destroy_snapshot(&self, full_name: &str) -> Result<()> {
        validate_snapshot_full_name(full_name)?;
        self.state
            .write()
            .unwrap()
            .snapshots
            .retain(|s| s.full_name != full_name);
        Ok(())
    }

    async fn load_zfs_key(&self, target: &str, _raw_key: &[u8]) -> Result<()> {
        let mut st = self.state.write().unwrap();
        for p in &mut st.pools {
            if p.name == target {
                p.key_status = Some("available".into());
            }
            for d in &mut p.datasets {
                if d.name == target || d.name.starts_with(&format!("{target}/")) {
                    d.key_status = "available".into();
                    d.mounted = true;
                }
            }
        }
        Ok(())
    }

    async fn unload_zfs_key(&self, target: &str) -> Result<()> {
        let mut st = self.state.write().unwrap();
        for p in &mut st.pools {
            if p.name == target {
                p.key_status = Some("unavailable".into());
            }
            for d in &mut p.datasets {
                if d.name == target || d.name.starts_with(&format!("{target}/")) {
                    d.key_status = "unavailable".into();
                    d.mounted = false;
                }
            }
        }
        Ok(())
    }

    async fn list_usb_devices(&self) -> Result<Vec<UsbTokenDevice>> {
        Ok(self.state.read().unwrap().usb_devices.clone())
    }

    async fn boot_geli_status(&self) -> Result<BootGeliStatus> {
        Ok(BootGeliStatus {
            provider: Some("nda1p3.eli".into()),
            algorithm: Some("AES-XTS".into()),
            key_length: Some(256),
            flags: vec!["BOOT".into(), "GELIBOOT".into(), "AUTORESIZE".into()],
            usb_boot_key_enrolled: false,
            backup_metadata_path: None,
            notes: "Mock GELI boot provider".into(),
        })
    }

    async fn protocol_status(&self, cfg: &ClusterConfig) -> Result<ProtocolStatus> {
        let st = self.state.read().unwrap();
        Ok(ProtocolStatus {
            rustfs: ServiceState {
                name: "rustfs".into(),
                installed: true,
                enabled: cfg.rustfs.enabled,
                running: st.rustfs_running,
                endpoint: Some(format!("http://127.0.0.1:{}", cfg.rustfs.s3_port)),
                version: Some("1.0.6".into()),
                details: "Mock RustFS S3 service".into(),
            },
            webdav: ServiceState {
                name: "webdav".into(),
                installed: true,
                enabled: cfg.webdav.enabled,
                running: cfg.webdav.enabled,
                endpoint: Some(format!("http://127.0.0.1:{}", cfg.webdav.port)),
                version: Some("embedded".into()),
                details: "Embedded Rust WebDAV".into(),
            },
            afs: ServiceState {
                name: "openafs".into(),
                installed: false,
                enabled: cfg.afs.enabled,
                running: false,
                endpoint: None,
                version: None,
                details: "Optional OpenAFS cell module".into(),
            },
            smb_disabled: st.smb_disabled,
            nfs_disabled: st.nfs_disabled,
        })
    }

    async fn service_action(&self, service: &str, action: &str) -> Result<String> {
        let mut st = self.state.write().unwrap();
        if service.contains("rustfs") {
            st.rustfs_running = action != "stop";
        }
        Ok(format!("service {service} {action} OK (mock)"))
    }

    async fn disable_legacy_protocols(&self) -> Result<Vec<String>> {
        let mut st = self.state.write().unwrap();
        st.smb_disabled = true;
        st.nfs_disabled = true;
        Ok(vec!["Disabled SMB and NFS (mock)".into()])
    }

    async fn detect_agents(&self) -> Result<Vec<DetectedAgent>> {
        Ok(vec![
            DetectedAgent {
                id: "agy".into(),
                display_name: "Antigravity CLI (agy)".into(),
                binary: "agy".into(),
                installed: true,
                version: Some("mock".into()),
                install_hint: "npm install -g @google/antigravity-cli".into(),
            },
            DetectedAgent {
                id: "claude".into(),
                display_name: "Claude Code".into(),
                binary: "claude".into(),
                installed: false,
                version: None,
                install_hint: "npm install -g @anthropic-ai/claude-code".into(),
            },
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clusternas_core::PoolTopology;

    #[tokio::test]
    async fn mock_pool_and_dataset_lifecycle() {
        let mock = MockBackend::new();
        let req = CreatePoolRequest {
            name: "tank".into(),
            topology: PoolTopology::Raidz2,
            disks: vec!["ada0".into(), "ada1".into(), "ada2".into(), "ada3".into()],
            cache_disks: vec![],
            log_disks: vec![],
            ashift: Some(12),
            compression: Some("lz4".into()),
            encrypt_with_token: true,
            force: false,
            wipe_disks: false,
        };
        let pool = mock.create_pool(&req, Some(&[7u8; 32])).await.unwrap();
        assert_eq!(pool.name, "tank");
        assert!(pool.encrypted);

        let ds = mock
            .create_dataset(
                &CreateDatasetRequest {
                    name: "tank/s3".into(),
                    compression: Some("zstd".into()),
                    quota: None,
                    recordsize: None,
                    mountpoint: None,
                    encrypt_with_token: false,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(ds.name, "tank/s3");

        let snap = mock.create_snapshot("tank/s3", "initial").await.unwrap();
        assert_eq!(snap.full_name, "tank/s3@initial");
        assert!(mock.destroy_pool("zroot").await.is_err());
    }
}
