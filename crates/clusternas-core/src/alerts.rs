use crate::models::{DiskInfo, HardwareTokenStatus, ProtocolStatus, ZfsPool};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::{broadcast, RwLock};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alert {
    pub id: String,
    pub code: String,
    pub severity: AlertSeverity,
    pub source: String,
    pub title: String,
    pub message: String,
    pub acknowledged: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertRule {
    pub id: String,
    pub name: String,
    pub metric: String,
    pub threshold: f64,
    pub severity: AlertSeverity,
    pub enabled: bool,
}

impl AlertRule {
    pub fn default_rules() -> Vec<Self> {
        vec![
            Self {
                id: "pool_capacity_warn".into(),
                name: "Pool Capacity Warning".into(),
                metric: "pool.capacity_pct".into(),
                threshold: 80.0,
                severity: AlertSeverity::Warning,
                enabled: true,
            },
            Self {
                id: "pool_capacity_crit".into(),
                name: "Pool Capacity Critical".into(),
                metric: "pool.capacity_pct".into(),
                threshold: 92.0,
                severity: AlertSeverity::Critical,
                enabled: true,
            },
            Self {
                id: "disk_temp_warn".into(),
                name: "Drive Temperature Warning (°C)".into(),
                metric: "disk.temperature_c".into(),
                threshold: 50.0,
                severity: AlertSeverity::Warning,
                enabled: true,
            },
            Self {
                id: "disk_temp_crit".into(),
                name: "Drive Temperature Critical (°C)".into(),
                metric: "disk.temperature_c".into(),
                threshold: 60.0,
                severity: AlertSeverity::Critical,
                enabled: true,
            },
            Self {
                id: "smart_failure".into(),
                name: "SMART Health Failure".into(),
                metric: "disk.smart_passed".into(),
                threshold: 1.0,
                severity: AlertSeverity::Critical,
                enabled: true,
            },
            Self {
                id: "token_missing".into(),
                name: "Hardware Token Absent".into(),
                metric: "keyvault.token_present".into(),
                threshold: 1.0,
                severity: AlertSeverity::Warning,
                enabled: true,
            },
        ]
    }
}

#[derive(Clone)]
pub struct AlertEngine {
    alerts: Arc<RwLock<VecDeque<Alert>>>,
    tx: broadcast::Sender<Alert>,
}

impl Default for AlertEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AlertEngine {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self {
            alerts: Arc::new(RwLock::new(VecDeque::with_capacity(200))),
            tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Alert> {
        self.tx.subscribe()
    }

    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }

    pub async fn emit(
        &self,
        code: impl Into<String>,
        severity: AlertSeverity,
        source: impl Into<String>,
        title: impl Into<String>,
        message: impl Into<String>,
    ) -> Alert {
        let code = code.into();
        let source = source.into();
        let title = title.into();
        let message = message.into();
        let now = Utc::now();

        let mut guard = self.alerts.write().await;
        if let Some(existing) = guard
            .iter_mut()
            .find(|a| a.code == code && a.source == source && !a.acknowledged)
        {
            existing.message = message;
            existing.severity = severity;
            existing.updated_at = now;
            return existing.clone();
        }

        let alert = Alert {
            id: Uuid::new_v4().to_string(),
            code,
            severity,
            source,
            title,
            message,
            acknowledged: false,
            created_at: now,
            updated_at: now,
        };
        if guard.len() >= 200 {
            guard.pop_back();
        }
        guard.push_front(alert.clone());
        let _ = self.tx.send(alert.clone());
        alert
    }

    pub async fn list(&self) -> Vec<Alert> {
        self.alerts.read().await.iter().cloned().collect()
    }

    pub async fn acknowledge(&self, id: &str) -> bool {
        let mut guard = self.alerts.write().await;
        if let Some(a) = guard.iter_mut().find(|a| a.id == id) {
            a.acknowledged = true;
            a.updated_at = Utc::now();
            return true;
        }
        false
    }

    pub async fn evaluate_snapshot(
        &self,
        rules: &[AlertRule],
        disks: &[DiskInfo],
        pools: &[ZfsPool],
        token: &HardwareTokenStatus,
        protocols: &ProtocolStatus,
    ) {
        let cap_warn = rules
            .iter()
            .find(|r| r.id == "pool_capacity_warn" && r.enabled)
            .map(|r| r.threshold as u32)
            .unwrap_or(80);
        let cap_crit = rules
            .iter()
            .find(|r| r.id == "pool_capacity_crit" && r.enabled)
            .map(|r| r.threshold as u32)
            .unwrap_or(92);
        let temp_warn = rules
            .iter()
            .find(|r| r.id == "disk_temp_warn" && r.enabled)
            .map(|r| r.threshold as i32)
            .unwrap_or(50);
        let temp_crit = rules
            .iter()
            .find(|r| r.id == "disk_temp_crit" && r.enabled)
            .map(|r| r.threshold as i32)
            .unwrap_or(60);

        for pool in pools {
            if pool.health != "ONLINE" {
                self.emit(
                    "POOL_DEGRADED",
                    AlertSeverity::Critical,
                    format!("zpool:{}", pool.name),
                    format!("ZFS pool '{}' is {}", pool.name, pool.health),
                    format!(
                        "Pool {} reported health {}. Inspect vdevs and run a scrub.",
                        pool.name, pool.health
                    ),
                )
                .await;
            }
            if pool.cap_pct >= cap_crit {
                self.emit(
                    "POOL_CAPACITY_CRITICAL",
                    AlertSeverity::Critical,
                    format!("zpool:{}", pool.name),
                    format!("Pool '{}' at {}% capacity", pool.name, pool.cap_pct),
                    format!("Pool {} exceeded critical threshold ({}%).", pool.name, cap_crit),
                )
                .await;
            } else if pool.cap_pct >= cap_warn {
                self.emit(
                    "POOL_CAPACITY_WARNING",
                    AlertSeverity::Warning,
                    format!("zpool:{}", pool.name),
                    format!("Pool '{}' at {}% capacity", pool.name, pool.cap_pct),
                    format!("Pool {} exceeded warning threshold ({}%).", pool.name, cap_warn),
                )
                .await;
            }
            if pool.encrypted && pool.key_status.as_deref() == Some("unavailable") {
                self.emit(
                    "POOL_LOCKED",
                    AlertSeverity::Warning,
                    format!("zpool:{}", pool.name),
                    format!("Encrypted pool '{}' is locked", pool.name),
                    "Insert hardware token or unlock volume in Key Vault.".to_string(),
                )
                .await;
            }
        }

        for disk in disks {
            if let Some(smart) = &disk.smart {
                if !smart.passed {
                    self.emit(
                        "DISK_SMART_FAILED",
                        AlertSeverity::Critical,
                        format!("disk:{}", disk.device),
                        format!("SMART health FAILED on {}", disk.device),
                        format!(
                            "Drive {} ({}) failed SMART assessment: {}",
                            disk.device, disk.serial, smart.raw_summary
                        ),
                    )
                    .await;
                }
                if let Some(temp) = smart.temperature_c {
                    if temp >= temp_crit {
                        self.emit(
                            "DISK_TEMP_CRITICAL",
                            AlertSeverity::Critical,
                            format!("disk:{}", disk.device),
                            format!("Drive {} temperature critical ({}°C)", disk.device, temp),
                            format!("Drive {} exceeded {}°C.", disk.device, temp_crit),
                        )
                        .await;
                    } else if temp >= temp_warn {
                        self.emit(
                            "DISK_TEMP_WARNING",
                            AlertSeverity::Warning,
                            format!("disk:{}", disk.device),
                            format!("Drive {} temperature elevated ({}°C)", disk.device, temp),
                            format!("Drive {} exceeded {}°C.", disk.device, temp_warn),
                        )
                        .await;
                    }
                }
                if smart.reallocated_sectors.unwrap_or(0) > 0 {
                    self.emit(
                        "DISK_REALLOCATED_SECTORS",
                        AlertSeverity::Warning,
                        format!("disk:{}", disk.device),
                        format!("Reallocated sectors on {}", disk.device),
                        format!(
                            "Drive {} reports {} reallocated sectors.",
                            disk.device,
                            smart.reallocated_sectors.unwrap_or(0)
                        ),
                    )
                    .await;
                }
            }
        }

        if token.usb_tokens.iter().all(|t| !t.enrolled) && !token.tpm2_sealed {
            self.emit(
                "KEYVAULT_UNENROLLED",
                AlertSeverity::Info,
                "keyvault",
                "Hardware key token not yet enrolled",
                "Attach a USB key token (or seal to TPM 2.0) in Hardware Token Vault to enable automatic unlock."
                    .to_string(),
            )
            .await;
        }

        if !protocols.nfs_disabled || !protocols.smb_disabled {
            self.emit(
                "LEGACY_PROTOCOL_ACTIVE",
                AlertSeverity::Warning,
                "protocols",
                "Legacy SMB/NFS service detected active",
                "ClusterNAS policy disables SMB and NFS in favor of RustFS (S3), WebDAV, and AFS."
                    .to_string(),
            )
            .await;
        }
    }
}
