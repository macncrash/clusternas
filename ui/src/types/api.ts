// Mirrors clusternas-core::models, config, alerts, and backup 1:1

export interface SystemTelemetry {
  hostname: string;
  os_version: string;
  uptime_seconds: number;
  cpu_model: string;
  cpu_cores: number;
  cpu_usage_pct: number;
  load_avg: [number, number, number];
  mem_total_bytes: number;
  mem_used_bytes: number;
  mem_arc_bytes: number;
  interfaces: NetworkInterface[];
  collected_at: string;
}

export interface NetworkInterface {
  name: string;
  addresses: string[];
  status: string;
  mtu: number;
  rx_bytes: number;
  tx_bytes: number;
  speed_mbps: number | null;
}

export type DiskMediaType = "nvme" | "ssd" | "hdd" | "usb" | "unknown";

export type DiskRole =
  | "boot"
  | "pool_member"
  | "cache_or_log"
  | "available"
  | "hardware_token";

export interface PartitionInfo {
  index: number;
  part_type: string;
  label: string | null;
  size_bytes: number;
}

export interface SmartHealth {
  passed: boolean;
  temperature_c: number | null;
  power_on_hours: number | null;
  reallocated_sectors: number | null;
  pending_sectors: number | null;
  wear_pct: number | null;
  model: string | null;
  firmware: string | null;
  raw_summary: string;
}

export interface DiskInfo {
  device: string;
  descr: string;
  serial: string;
  mediasize_bytes: number;
  sectorsize: number;
  rotation_rate: number;
  media_type: DiskMediaType;
  role: DiskRole;
  pool: string | null;
  partitions: PartitionInfo[];
  smart: SmartHealth | null;
}

export interface ZfsVdev {
  name: string;
  vdev_type: string;
  state: string;
  read_errors: number;
  write_errors: number;
  cksum_errors: number;
  children: ZfsVdev[];
}

export interface ZfsDataset {
  name: string;
  used_bytes: number;
  avail_bytes: number;
  refer_bytes: number;
  mountpoint: string;
  compression: string;
  quota: string | null;
  encryption: string;
  key_status: string;
  key_location: string;
  mounted: boolean;
}

export interface ZfsPool {
  name: string;
  health: string;
  size_bytes: number;
  alloc_bytes: number;
  free_bytes: number;
  frag_pct: number;
  cap_pct: number;
  dedup: string;
  encrypted: boolean;
  key_status: string | null;
  scan_summary: string | null;
  vdevs: ZfsVdev[];
  datasets: ZfsDataset[];
}

export interface ZfsSnapshot {
  full_name: string;
  dataset: string;
  snap_name: string;
  used_bytes: number;
  refer_bytes: number;
  creation: string;
}

export type PoolTopology = "stripe" | "mirror" | "raidz1" | "raidz2" | "raidz3";

export interface CreatePoolRequest {
  name: string;
  topology: PoolTopology;
  disks: string[];
  cache_disks: string[];
  log_disks: string[];
  ashift: number | null;
  compression: string | null;
  encrypt_with_token: boolean;
  force: boolean;
  wipe_disks: boolean;
}

export interface CreateDatasetRequest {
  name: string;
  compression: string | null;
  quota: string | null;
  recordsize: string | null;
  mountpoint: string | null;
  encrypt_with_token: boolean;
}

export interface ServiceState {
  name: string;
  installed: boolean;
  enabled: boolean;
  running: boolean;
  endpoint: string | null;
  version: string | null;
  details: string;
}

export interface ProtocolStatus {
  rustfs: ServiceState;
  webdav: ServiceState;
  afs: ServiceState;
  smb_disabled: boolean;
  nfs_disabled: boolean;
}

export interface S3Config {
  endpoint: string;
  console_url: string;
  access_key: string;
  data_dir: string;
  running: boolean;
}

export interface S3Bucket {
  name: string;
  created_at: string | null;
  object_count: number;
  size_bytes: number;
  dataset_path: string | null;
}

export interface S3ObjectEntry {
  key: string;
  size_bytes: number;
  last_modified: string | null;
  etag: string | null;
}

export interface WebDavShare {
  id: string;
  name: string;
  url_path: string;
  fs_path: string;
  dataset: string | null;
  read_only: boolean;
  enabled: boolean;
  allowed_users: string[];
}

export interface WebDavUserSummary {
  username: string;
  read_only: boolean;
}

export interface WebDavState {
  port: number;
  enabled: boolean;
  shares: WebDavShare[];
  users: WebDavUserSummary[];
}

export interface AfsConfig {
  enabled: boolean;
  cell_name: string;
  data_path: string;
  notes: string;
}

export interface AfsStatus extends AfsConfig {
  installed: boolean;
  running: boolean;
}

export type VaultBackend =
  | "usb_token"
  | "usb_plus_tpm2"
  | "tpm2_hardware"
  | "software_passphrase"
  | "uninitialized";

export type UsbTokenKind = "mass_storage_key" | "fido2_or_piv" | "other_usb";

export interface UsbTokenDevice {
  ugen: string;
  vendor: string;
  product: string;
  vendor_id: string;
  product_id: string;
  block_device: string | null;
  token_kind: UsbTokenKind;
  enrolled: boolean;
  label: string | null;
}

export interface EnrolledVolumeKey {
  target: string;
  kind: string;
  key_id: string;
  backend: VaultBackend;
  unlocked: boolean;
  enrolled_at: string;
}

export interface BootGeliStatus {
  provider: string | null;
  algorithm: string | null;
  key_length: number | null;
  flags: string[];
  usb_boot_key_enrolled: boolean;
  backup_metadata_path: string | null;
  notes: string;
}

export interface HardwareTokenStatus {
  tpm2_present: boolean;
  tpm2_device: string | null;
  tpm2_sealed: boolean;
  usb_tokens: UsbTokenDevice[];
  active_vault_backend: VaultBackend;
  vault_unlocked: boolean;
  enrolled_volumes: EnrolledVolumeKey[];
  boot_geli: BootGeliStatus;
}

export interface BootMigrationPlan {
  provider?: string | null;
  usb_device?: string | null;
  ready_to_execute: boolean;
  warnings: string[];
  commands_preview: string[];
  backup_path: string;
}

export type AlertSeverity = "info" | "warning" | "critical";

export interface Alert {
  id: string;
  code: string;
  severity: AlertSeverity;
  source: string;
  title: string;
  message: string;
  acknowledged: boolean;
  created_at: string;
  updated_at: string;
}

export interface AlertRule {
  id: string;
  name: string;
  metric: string;
  threshold: number;
  severity: AlertSeverity;
  enabled: boolean;
}

export interface DetectedAgent {
  id: string;
  display_name: string;
  binary: string;
  installed: boolean;
  version: string | null;
  install_hint: string;
}

export interface AgentInfo {
  selected_agent: string;
  installed_agents: DetectedAgent[];
  mcp_endpoint: string;
  mcp_stdio_bin: string;
  active_subscribers: number;
}

export interface AgentChatRequest {
  message: string;
  agent?: string | null;
  approve_action_id?: string | null;
}

export interface AgentToolTrace {
  tool: string;
  arguments: unknown;
  status: string;
  summary: string;
}

export interface PendingAgentAction {
  id: string;
  tool: string;
  description: string;
  arguments: unknown;
  risk: string;
}

export interface AgentChatResponse {
  reply: string;
  tool_calls: AgentToolTrace[];
  pending_approval: PendingAgentAction | null;
  agent_used: string;
  timestamp: string;
}

export interface McpToolDef {
  name: string;
  description?: string;
  inputSchema?: unknown;
  [key: string]: unknown;
}

export interface McpResourceDef {
  uri: string;
  name?: string;
  description?: string;
  mimeType?: string;
  [key: string]: unknown;
}

export interface McpInfo {
  endpoint: string;
  stdio_bin: string;
  tools: McpToolDef[];
  resources: McpResourceDef[];
  active_subscribers: number;
}

export interface ServerConfig {
  bind_addr: string;
  http_port: number;
  https_port: number;
  tls_cert_path: string;
  tls_key_path: string;
  data_dir: string;
  api_token_hash: string | null;
  admin_user: string;
}

export interface RustFsConfig {
  enabled: boolean;
  binary_path: string;
  bind_addr: string;
  s3_port: number;
  console_port: number;
  data_dir: string;
  dataset: string | null;
  access_key: string;
  secret_key: string;
  tls_enabled: boolean;
}

export interface WebDavUser {
  username: string;
  password_hash: string;
  read_only: boolean;
}

export interface WebDavConfig {
  enabled: boolean;
  bind_addr: string;
  port: number;
  shares: WebDavShare[];
  users: WebDavUser[];
}

export interface KeyVaultConfig {
  backend: VaultBackend;
  vault_dir: string;
  usb_partition_label: string;
  usb_mount_point: string;
  tpm2_enabled: boolean;
  auto_unlock_on_boot: boolean;
}

export interface AgentConfig {
  preferred_agent: string;
  mcp_enabled: boolean;
  openai_base_url: string | null;
  openai_model: string | null;
  openai_api_key: string | null;
  require_approval_for_mutations: boolean;
}

export interface ClusterConfig {
  schema_version: number;
  node_name: string;
  server: ServerConfig;
  rustfs: RustFsConfig;
  webdav: WebDavConfig;
  afs: AfsConfig;
  keyvault: KeyVaultConfig;
  agent: AgentConfig;
  alerts: AlertRule[];
}

export type BackupFormat = "redacted_json" | "encrypted_full";

export interface BackupMetadata {
  schema_version: number;
  node_name: string;
  created_at: string;
  format: BackupFormat;
  sha256: string;
}

export interface BackupBundle {
  metadata: BackupMetadata;
  config: ClusterConfig | null;
  salt_b64: string | null;
  nonce_b64: string | null;
  ciphertext_b64: string | null;
}

export interface ConfigRestoreResponse {
  ok: boolean;
  diff_summary: string[];
  applied: boolean;
}

export interface OkMessageResponse {
  ok: boolean;
  message: string;
}

export interface EnrollResponse {
  ok: boolean;
  recovery_key_hex: string;
  message: string;
}

export type UserRole = "admin" | "read_write" | "read_only";
export type AuthSource = "local_vault" | "system_bsd";

export interface AuthUser {
  username: string;
  role: UserRole;
  source: AuthSource;
  client_ip: string;
}

export interface AuthStatus {
  auth_enabled: boolean;
  needs_setup: boolean;
  has_local_users: boolean;
  allow_bsd_system_auth: boolean;
  bsd_wheel_is_admin: boolean;
  authenticated: boolean;
  user: AuthUser | null;
  client_ip: string;
}

export interface PublicUserAccount {
  username: string;
  role: UserRole;
  source: AuthSource;
  enabled: boolean;
  created_at: string;
  last_login: string | null;
}

export interface SessionInfo {
  token_id: string;
  username: string;
  role: UserRole;
  source: AuthSource;
  client_ip: string;
  created_at: string;
  expires_at: string;
}

export interface LocalBsdUser {
  username: string;
  uid: number;
  in_wheel: boolean;
}

export interface AccessConfigResponse {
  auth_enabled: boolean;
  allow_bsd_system_auth: boolean;
  bsd_wheel_is_admin: boolean;
  session_ttl_hours: number;
  mcp_ip_whitelist_enabled: boolean;
  mcp_require_token: boolean;
  mcp_allowed_cidrs: string[];
  web_ip_whitelist_enabled: boolean;
  web_allowed_cidrs: string[];
  users: PublicUserAccount[];
  active_sessions: SessionInfo[];
  local_bsd_users: LocalBsdUser[];
  client_ip: string;
}

export interface EntropyHealth {
  samples: number;
  rct_passed: boolean;
  apt_passed: boolean;
  ones_fraction: number | null;
  sources: string[];
  error: string | null;
}

export interface SshPqStatus {
  hardening_profile_installed: boolean;
  kex_algorithms: string[];
  ciphers: string[];
  macs: string[];
  rekey_limit: string;
  pq_kex_preferred: boolean;
  legacy_nist_curves_removed: boolean;
  rekey_limit_enforced: boolean;
}

export interface EntropyStatus {
  urandom_devd_installed: boolean;
  urandom_cli_installed: boolean;
  socket_path: string;
  socket_present: boolean;
  socket_streaming: boolean;
  keyvault_mixing_active: boolean;
  tpm2_entropy_mixing: boolean;
  urandom_server_running: boolean;
  urandom_server_url: string;
  kernel_random_sources: string;
  health: EntropyHealth;
  ssh_pq: SshPqStatus;
  checked_at: string;
}

export interface EntropyPassphraseResponse {
  passphrase: string;
  words: number;
  bits: number;
  wordlist: string;
  source: string;
}

export interface AppPackage {
  id: string;
  name: string;
  tagline: string;
  description: string;
  category: string;
  version: string;
  homepage: string;
  license: string;
  featured: boolean;
  installed: boolean;
  enabled: boolean;
  running: boolean;
  can_install: boolean;
  can_uninstall: boolean;
  can_control: boolean;
  open_tab: NavTab | null;
  ports: number[];
  endpoints: string[];
  storage_backend: string;
  auto_config_summary: string[];
  status_detail: string;
}

export interface AppActionResponse {
  ok: boolean;
  app_id: string;
  message: string;
  steps?: string[];
  apps: AppPackage[];
}

export interface ForgeStatus {
  installed: boolean;
  running: boolean;
  git_port: number;
  api_port: number;
  git_base_url: string;
  s3_bucket: string;
  s3_object_count: number;
  s3_total_bytes: number;
  repo_count: number;
}

export interface ForgeRepoSummary {
  key: string;
  default_branch: string;
  object_format: string;
  last_push: string | null;
  description: string;
  created_by: string;
  clone_url: string;
}

export interface ForgeTreeEntry {
  name: string;
  path: string;
  kind: "tree" | "blob" | string;
  mode: string;
  oid: string;
  size: number | null;
}

export interface ForgeCommitSummary {
  sha: string;
  short_sha: string;
  author: string;
  email: string;
  date: string;
  subject: string;
}

export interface ForgeRepoOverview {
  key: string;
  description: string;
  default_branch: string;
  active_ref: string;
  path: string;
  clone_url: string;
  branches: string[];
  tags: string[];
  tree: ForgeTreeEntry[];
  commits: ForgeCommitSummary[];
  readme: string | null;
  is_empty: boolean;
}

export interface ForgeBlobResponse {
  repo: string;
  ref: string;
  path: string;
  size: number;
  is_binary: boolean;
  truncated: boolean;
  content: string | null;
}

export type NavTab =
  | "overview"
  | "storage"
  | "sharing"
  | "apps"
  | "forge"
  | "keyvault"
  | "agent"
  | "access"
  | "system";
