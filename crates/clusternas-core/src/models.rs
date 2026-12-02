use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemTelemetry {
    pub hostname: String,
    pub os_version: String,
    pub uptime_seconds: u64,
    pub cpu_model: String,
    pub cpu_cores: u32,
    pub cpu_usage_pct: f32,
    pub load_avg: [f64; 3],
    pub mem_total_bytes: u64,
    pub mem_used_bytes: u64,
    pub mem_arc_bytes: u64,
    pub interfaces: Vec<NetworkInterface>,
    pub collected_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInterface {
    pub name: String,
    pub addresses: Vec<String>,
    pub status: String,
    pub mtu: u32,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub speed_mbps: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    pub device: String,
    pub descr: String,
    pub serial: String,
    pub mediasize_bytes: u64,
    pub sectorsize: u32,
    pub rotation_rate: u32,
    pub media_type: DiskMediaType,
    pub role: DiskRole,
    pub pool: Option<String>,
    pub partitions: Vec<PartitionInfo>,
    pub smart: Option<SmartHealth>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskMediaType {
    Nvme,
    Ssd,
    Hdd,
    Usb,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskRole {
    Boot,
    PoolMember,
    CacheOrLog,
    Available,
    HardwareToken,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionInfo {
    pub index: u32,
    pub part_type: String,
    pub label: Option<String>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartHealth {
    pub passed: bool,
    pub temperature_c: Option<i32>,
    pub power_on_hours: Option<u64>,
    pub reallocated_sectors: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub wear_pct: Option<u32>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    pub raw_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZfsPool {
    pub name: String,
    pub health: String,
    pub size_bytes: u64,
    pub alloc_bytes: u64,
    pub free_bytes: u64,
    pub frag_pct: u32,
    pub cap_pct: u32,
    pub dedup: String,
    pub encrypted: bool,
    pub key_status: Option<String>,
    pub scan_summary: Option<String>,
    pub vdevs: Vec<ZfsVdev>,
    pub datasets: Vec<ZfsDataset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZfsVdev {
    pub name: String,
    pub vdev_type: String,
    pub state: String,
    pub read_errors: u64,
    pub write_errors: u64,
    pub cksum_errors: u64,
    pub children: Vec<ZfsVdev>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZfsDataset {
    pub name: String,
    pub used_bytes: u64,
    pub avail_bytes: u64,
    pub refer_bytes: u64,
    pub mountpoint: String,
    pub compression: String,
    pub quota: Option<String>,
    pub encryption: String,
    pub key_status: String,
    pub key_location: String,
    pub mounted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZfsSnapshot {
    pub full_name: String,
    pub dataset: String,
    pub snap_name: String,
    pub used_bytes: u64,
    pub refer_bytes: u64,
    pub creation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePoolRequest {
    pub name: String,
    pub topology: PoolTopology,
    pub disks: Vec<String>,
    pub cache_disks: Vec<String>,
    pub log_disks: Vec<String>,
    pub ashift: Option<u32>,
    pub compression: Option<String>,
    pub encrypt_with_token: bool,
    pub force: bool,
    pub wipe_disks: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolTopology {
    Stripe,
    Mirror,
    Raidz1,
    Raidz2,
    Raidz3,
}

impl PoolTopology {
    pub fn zpool_keyword(self) -> Option<&'static str> {
        match self {
            Self::Stripe => None,
            Self::Mirror => Some("mirror"),
            Self::Raidz1 => Some("raidz1"),
            Self::Raidz2 => Some("raidz2"),
            Self::Raidz3 => Some("raidz3"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateDatasetRequest {
    pub name: String,
    pub compression: Option<String>,
    pub quota: Option<String>,
    pub recordsize: Option<String>,
    pub mountpoint: Option<String>,
    pub encrypt_with_token: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtocolStatus {
    pub rustfs: ServiceState,
    pub webdav: ServiceState,
    pub afs: ServiceState,
    pub smb_disabled: bool,
    pub nfs_disabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceState {
    pub name: String,
    pub installed: bool,
    pub enabled: bool,
    pub running: bool,
    pub endpoint: Option<String>,
    pub version: Option<String>,
    pub details: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3Bucket {
    pub name: String,
    pub created_at: Option<String>,
    pub object_count: u64,
    pub size_bytes: u64,
    pub dataset_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3ObjectEntry {
    pub key: String,
    pub size_bytes: u64,
    pub last_modified: Option<String>,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDavShare {
    pub id: String,
    pub name: String,
    pub url_path: String,
    pub fs_path: String,
    pub dataset: Option<String>,
    pub read_only: bool,
    pub enabled: bool,
    pub allowed_users: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareTokenStatus {
    pub tpm2_present: bool,
    pub tpm2_device: Option<String>,
    pub tpm2_sealed: bool,
    pub usb_tokens: Vec<UsbTokenDevice>,
    pub active_vault_backend: VaultBackend,
    pub vault_unlocked: bool,
    pub enrolled_volumes: Vec<EnrolledVolumeKey>,
    pub boot_geli: BootGeliStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultBackend {
    UsbToken,
    UsbPlusTpm2,
    Tpm2Hardware,
    SoftwarePassphrase,
    Uninitialized,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsbTokenDevice {
    pub ugen: String,
    pub vendor: String,
    pub product: String,
    pub vendor_id: String,
    pub product_id: String,
    pub block_device: Option<String>,
    pub token_kind: UsbTokenKind,
    pub enrolled: bool,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbTokenKind {
    MassStorageKey,
    Fido2OrPiv,
    OtherUsb,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrolledVolumeKey {
    pub target: String,
    pub kind: String,
    pub key_id: String,
    pub backend: VaultBackend,
    pub unlocked: bool,
    pub enrolled_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootGeliStatus {
    pub provider: Option<String>,
    pub algorithm: Option<String>,
    pub key_length: Option<u32>,
    pub flags: Vec<String>,
    pub usb_boot_key_enrolled: bool,
    pub backup_metadata_path: Option<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentInfo {
    pub selected_agent: String,
    pub installed_agents: Vec<DetectedAgent>,
    pub mcp_endpoint: String,
    pub mcp_stdio_bin: String,
    pub active_subscribers: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedAgent {
    pub id: String,
    pub display_name: String,
    pub binary: String,
    pub installed: bool,
    pub version: Option<String>,
    pub install_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentChatRequest {
    pub message: String,
    pub agent: Option<String>,
    pub approve_action_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentChatResponse {
    pub reply: String,
    pub tool_calls: Vec<AgentToolTrace>,
    pub pending_approval: Option<PendingAgentAction>,
    pub agent_used: String,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentToolTrace {
    pub tool: String,
    pub arguments: serde_json::Value,
    pub status: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingAgentAction {
    pub id: String,
    pub tool: String,
    pub description: String,
    pub arguments: serde_json::Value,
    pub risk: String,
}
