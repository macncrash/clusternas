pub mod freebsd;
pub mod mock;
pub mod parsers;
pub mod validation;

pub use freebsd::FreeBsdBackend;
pub use mock::MockBackend;

use anyhow::Result;
use async_trait::async_trait;
use clusternas_core::{
    BootGeliStatus, ClusterConfig, CreateDatasetRequest, CreatePoolRequest, DetectedAgent,
    DiskInfo, ProtocolStatus, SystemTelemetry, UsbTokenDevice, ZfsDataset, ZfsPool, ZfsSnapshot,
};

#[async_trait]
pub trait SystemBackend: Send + Sync {
    async fn telemetry(&self) -> Result<SystemTelemetry>;
    async fn list_disks(&self) -> Result<Vec<DiskInfo>>;
    async fn wipe_disk(&self, device: &str) -> Result<String>;
    async fn run_smart_test(&self, device: &str, mode: &str) -> Result<String>;
    async fn list_pools(&self) -> Result<Vec<ZfsPool>>;
    async fn create_pool(
        &self,
        req: &CreatePoolRequest,
        raw_key: Option<&[u8]>,
    ) -> Result<ZfsPool>;
    async fn destroy_pool(&self, name: &str) -> Result<()>;
    async fn scrub_pool(&self, name: &str) -> Result<()>;
    async fn create_dataset(
        &self,
        req: &CreateDatasetRequest,
        raw_key: Option<&[u8]>,
    ) -> Result<ZfsDataset>;
    async fn destroy_dataset(&self, name: &str) -> Result<()>;
    async fn list_snapshots(&self, dataset: Option<&str>) -> Result<Vec<ZfsSnapshot>>;
    async fn create_snapshot(&self, dataset: &str, snap_name: &str) -> Result<ZfsSnapshot>;
    async fn rollback_snapshot(&self, full_name: &str) -> Result<()>;
    async fn destroy_snapshot(&self, full_name: &str) -> Result<()>;
    async fn load_zfs_key(&self, target: &str, raw_key: &[u8]) -> Result<()>;
    async fn unload_zfs_key(&self, target: &str) -> Result<()>;
    async fn list_usb_devices(&self) -> Result<Vec<UsbTokenDevice>>;
    async fn boot_geli_status(&self) -> Result<BootGeliStatus>;
    async fn protocol_status(&self, cfg: &ClusterConfig) -> Result<ProtocolStatus>;
    async fn service_action(&self, service: &str, action: &str) -> Result<String>;
    async fn disable_legacy_protocols(&self) -> Result<Vec<String>>;
    async fn detect_agents(&self) -> Result<Vec<DetectedAgent>>;
}
