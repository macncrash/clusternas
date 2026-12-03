use crate::auth::SessionStore;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use clusternas_core::{
    Alert, AlertEngine, BackupBundle, ClusterConfig, CreateDatasetRequest, DiskInfo,
    HardwareTokenStatus, PendingAgentAction, ProtocolStatus, S3Bucket, SystemTelemetry,
    WebDavConfig, WebDavShare, ZfsDataset, ZfsPool, ZfsSnapshot,
};
use clusternas_keyvault::KeyVaultManager;
use clusternas_mcp::{McpDataProvider, McpServer, S3Client};
use clusternas_sys::SystemBackend;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{broadcast, RwLock};
use tracing::warn;

#[derive(Clone)]
pub struct AppState {
    pub config_path: PathBuf,
    pub config: Arc<RwLock<ClusterConfig>>,
    pub webdav_config: Arc<RwLock<WebDavConfig>>,
    pub sys: Arc<dyn SystemBackend>,
    pub keyvault: Arc<RwLock<KeyVaultManager>>,
    pub alerts: AlertEngine,
    pub telemetry_tx: broadcast::Sender<SystemTelemetry>,
    pub pending_actions: Arc<RwLock<HashMap<String, PendingAgentAction>>>,
    pub mcp_server: Arc<RwLock<Option<Arc<McpServer>>>>,
    pub sessions: SessionStore,
}

impl AppState {
    pub fn new(
        config_path: PathBuf,
        config: ClusterConfig,
        sys: Arc<dyn SystemBackend>,
    ) -> Self {
        let webdav_config = Arc::new(RwLock::new(config.webdav.clone()));
        let keyvault = Arc::new(RwLock::new(KeyVaultManager::new(config.keyvault.clone())));
        let (telemetry_tx, _) = broadcast::channel(64);
        Self {
            config_path,
            config: Arc::new(RwLock::new(config)),
            webdav_config,
            sys,
            keyvault,
            alerts: AlertEngine::new(),
            telemetry_tx,
            pending_actions: Arc::new(RwLock::new(HashMap::new())),
            mcp_server: Arc::new(RwLock::new(None)),
            sessions: SessionStore::new(),
        }
    }

    pub async fn save_config(&self) -> Result<()> {
        let cfg = self.config.read().await.clone();
        cfg.save(&self.config_path)?;
        *self.webdav_config.write().await = cfg.webdav.clone();
        Ok(())
    }

    pub async fn s3_client(&self) -> S3Client {
        let cfg = self.config.read().await;
        let scheme = if cfg.rustfs.tls_enabled { "https" } else { "http" };
        let endpoint = format!("{}://127.0.0.1:{}", scheme, cfg.rustfs.s3_port);
        S3Client::new(
            endpoint,
            cfg.rustfs.access_key.clone(),
            cfg.rustfs.secret_key.clone(),
            "us-east-1".to_string(),
        )
    }

    pub async fn sync_rustfs_env(&self) -> Result<()> {
        let cfg = self.config.read().await;
        let env_path = self
            .config_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("/usr/local/etc/clusternas"))
            .join("rustfs.env");
        if let Some(parent) = env_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = format!(
            "RUSTFS_ACCESS_KEY={}\nRUSTFS_SECRET_KEY={}\nRUSTFS_ADDRESS={}:{}\nRUSTFS_CONSOLE_ADDRESS={}:{}\nRUSTFS_CONSOLE_ENABLE=true\nRUSTFS_VOLUMES={}\n",
            cfg.rustfs.access_key,
            cfg.rustfs.secret_key,
            cfg.rustfs.bind_addr,
            cfg.rustfs.s3_port,
            cfg.rustfs.bind_addr,
            cfg.rustfs.console_port,
            cfg.rustfs.data_dir.display(),
        );
        std::fs::write(&env_path, body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&env_path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub async fn hardware_token_status(&self) -> Result<HardwareTokenStatus> {
        let usb = self.sys.list_usb_devices().await.unwrap_or_default();
        let geli = self.sys.boot_geli_status().await.unwrap_or_else(|_| {
            clusternas_core::BootGeliStatus {
                provider: None,
                algorithm: None,
                key_length: None,
                flags: vec![],
                usb_boot_key_enrolled: false,
                backup_metadata_path: None,
                notes: "GELI status unavailable".into(),
            }
        });
        let kv = self.keyvault.read().await;
        kv.status(usb, geli)
    }

    /// Attempt to unlock all hardware-token-enrolled ZFS volumes (used on boot & manual unlock-all).
    pub async fn unlock_all_enrolled_volumes(&self) -> Result<Vec<String>> {
        let volumes = {
            let kv = self.keyvault.read().await;
            kv.list_enrolled_volumes()?
        };
        let mut unlocked = Vec::new();
        for vol in volumes {
            let raw_key = {
                let kv = self.keyvault.read().await;
                kv.retrieve_volume_key(&vol.target)
            };
            match raw_key {
                Ok(key) => {
                    if let Err(e) = self.sys.load_zfs_key(&vol.target, &key).await {
                        warn!(target = %vol.target, error = %e, "failed to load ZFS key");
                    } else {
                        unlocked.push(vol.target);
                    }
                }
                Err(e) => {
                    warn!(target = %vol.target, error = %e, "failed to unseal volume key");
                }
            }
        }
        Ok(unlocked)
    }
}

#[async_trait]
impl McpDataProvider for AppState {
    async fn telemetry(&self) -> Result<SystemTelemetry> {
        self.sys.telemetry().await
    }

    async fn list_disks(&self) -> Result<Vec<DiskInfo>> {
        self.sys.list_disks().await
    }

    async fn list_pools(&self) -> Result<Vec<ZfsPool>> {
        self.sys.list_pools().await
    }

    async fn create_dataset(&self, req: CreateDatasetRequest) -> Result<ZfsDataset> {
        let raw_key = if req.encrypt_with_token {
            let kv = self.keyvault.read().await;
            Some(kv.generate_and_store_volume_key(&req.name, "zfs_dataset")?)
        } else {
            None
        };
        self.sys.create_dataset(&req, raw_key.as_deref()).await
    }

    async fn create_snapshot(&self, dataset: &str, snap_name: &str) -> Result<ZfsSnapshot> {
        self.sys.create_snapshot(dataset, snap_name).await
    }

    async fn trigger_scrub(&self, pool: &str) -> Result<String> {
        self.sys.scrub_pool(pool).await?;
        Ok(format!("Started online ZFS scrub on pool '{pool}'"))
    }

    async fn protocol_status(&self) -> Result<ProtocolStatus> {
        let cfg = self.config.read().await.clone();
        self.sys.protocol_status(&cfg).await
    }

    async fn list_s3_buckets(&self) -> Result<Vec<S3Bucket>> {
        let client = self.s3_client().await;
        client.list_buckets().await
    }

    async fn create_s3_bucket(&self, name: &str) -> Result<()> {
        let client = self.s3_client().await;
        client.create_bucket(name).await
    }

    async fn list_webdav_shares(&self) -> Result<Vec<WebDavShare>> {
        let cfg = self.config.read().await;
        Ok(cfg.webdav.shares.clone())
    }

    async fn token_status(&self) -> Result<HardwareTokenStatus> {
        self.hardware_token_status().await
    }

    async fn list_alerts(&self) -> Result<Vec<Alert>> {
        Ok(self.alerts.list().await)
    }

    async fn acknowledge_alert(&self, id: &str) -> Result<bool> {
        Ok(self.alerts.acknowledge(id).await)
    }

    async fn export_redacted_config(&self) -> Result<BackupBundle> {
        let cfg = self.config.read().await;
        BackupBundle::export_redacted(&cfg)
    }

    fn alert_engine(&self) -> AlertEngine {
        self.alerts.clone()
    }
}

pub fn format_bytes_human(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

pub fn extract_first_token_after<'a>(text: &'a str, keywords: &[&str]) -> Option<&'a str> {
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        let lower = w.to_ascii_lowercase();
        if keywords.iter().any(|k| lower == *k) {
            if let Some(next) = words.get(i + 1) {
                let cleaned = next.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/' && c != '-' && c != '_' && c != '@' && c != '.');
                if !cleaned.is_empty() {
                    return Some(cleaned);
                }
            }
        }
    }
    None
}

pub fn require_non_empty(val: &str, field: &str) -> Result<String> {
    let t = val.trim();
    if t.is_empty() {
        return Err(anyhow!("{field} must not be empty"));
    }
    Ok(t.to_string())
}
