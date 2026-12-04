import type {
  AccessConfigResponse,
  AfsStatus,
  AgentChatRequest,
  AgentChatResponse,
  AgentInfo,
  Alert,
  AppActionResponse,
  AppPackage,
  AuthSource,
  AuthStatus,
  BackupBundle,
  BackupFormat,
  BootMigrationPlan,
  ConfigRestoreResponse,
  CreateDatasetRequest,
  CreatePoolRequest,
  DiskInfo,
  EnrollResponse,
  EntropyPassphraseResponse,
  EntropyStatus,
  ForgeBlobResponse,
  ForgeRepoOverview,
  ForgeRepoSummary,
  ForgeStatus,
  HardwareTokenStatus,
  McpInfo,
  OkMessageResponse,
  ProtocolStatus,
  PublicUserAccount,
  S3Bucket,
  S3Config,
  S3ObjectEntry,
  SessionInfo,
  SshPqStatus,
  SystemTelemetry,
  UserRole,
  WebDavShare,
  WebDavState,
  ZfsDataset,
  ZfsPool,
  ZfsSnapshot,
} from "../types/api";

const BASE_URL = "";

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function request<T>(
  path: string,
  options: RequestInit = {}
): Promise<T> {
  const headers: Record<string, string> = {
    ...(options.headers as Record<string, string> | undefined),
  };
  if (options.body && !headers["Content-Type"]) {
    headers["Content-Type"] = "application/json";
  }

  const res = await fetch(`${BASE_URL}${path}`, {
    credentials: "same-origin",
    ...options,
    headers,
  });

  if (!res.ok) {
    let detail = `${res.status} ${res.statusText}`;
    try {
      const text = await res.text();
      if (text) {
        try {
          const parsed = JSON.parse(text) as {
            error?: string;
            message?: string;
          };
          detail = parsed.error || parsed.message || text;
        } catch {
          detail = text;
        }
      }
    } catch {
      // ignore body read error
    }
    throw new ApiError(res.status, detail);
  }

  if (res.status === 204) {
    return undefined as T;
  }

  return (await res.json()) as T;
}

export const api = {
  // Authentication & Access Control (RBAC + IP Whitelists)
  getAuthStatus: () => request<AuthStatus>("/api/auth/status"),
  setupAdmin: (username: string, password: string) =>
    request<{ ok: boolean; session: SessionInfo; token: string }>("/api/auth/setup", {
      method: "POST",
      body: JSON.stringify({ username, password }),
    }),
  login: (username: string, password: string) =>
    request<{ ok: boolean; session: SessionInfo; token: string }>("/api/auth/login", {
      method: "POST",
      body: JSON.stringify({ username, password }),
    }),
  logout: () => request<{ ok: boolean }>("/api/auth/logout", { method: "POST" }),
  getAccessConfig: () => request<AccessConfigResponse>("/api/access/config"),
  updateAccessSettings: (body: {
    auth_enabled: boolean;
    allow_bsd_system_auth: boolean;
    bsd_wheel_is_admin: boolean;
    session_ttl_hours: number;
    mcp_ip_whitelist_enabled: boolean;
    mcp_require_token: boolean;
    mcp_allowed_cidrs: string[];
    web_ip_whitelist_enabled: boolean;
    web_allowed_cidrs: string[];
  }) =>
    request<{ ok: boolean }>("/api/access/settings", {
      method: "PUT",
      body: JSON.stringify(body),
    }),
  createAccessUser: (body: {
    username: string;
    role: UserRole;
    source: AuthSource;
    password?: string;
    enabled?: boolean;
  }) =>
    request<PublicUserAccount>("/api/access/users", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  updateAccessUser: (
    username: string,
    body: { role?: UserRole; enabled?: boolean; password?: string }
  ) =>
    request<PublicUserAccount>(`/api/access/users/${encodeURIComponent(username)}`, {
      method: "PUT",
      body: JSON.stringify(body),
    }),
  deleteAccessUser: (username: string) =>
    request<{ ok: boolean }>(`/api/access/users/${encodeURIComponent(username)}`, {
      method: "DELETE",
    }),
  revokeAllSessions: () =>
    request<{ ok: boolean; revoked: number }>("/api/access/sessions/revoke-all", {
      method: "POST",
    }),

  // Telemetry & Disks
  getTelemetry: () => request<SystemTelemetry>("/api/telemetry"),
  getDisks: () => request<DiskInfo[]>("/api/disks"),
  wipeDisk: (device: string) =>
    request<OkMessageResponse>(`/api/disks/${encodeURIComponent(device)}/wipe`, {
      method: "POST",
    }),
  smartTestDisk: (device: string, mode: "short" | "long") =>
    request<OkMessageResponse>(
      `/api/disks/${encodeURIComponent(device)}/smart-test`,
      {
        method: "POST",
        body: JSON.stringify({ mode }),
      }
    ),

  // ZFS Pools, Datasets & Snapshots
  getPools: () => request<ZfsPool[]>("/api/pools"),
  createPool: (body: CreatePoolRequest) =>
    request<ZfsPool>("/api/pools", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deletePool: (name: string) =>
    request<{ ok: boolean }>(`/api/pools/${encodeURIComponent(name)}`, {
      method: "DELETE",
    }),
  scrubPool: (name: string) =>
    request<OkMessageResponse>(
      `/api/pools/${encodeURIComponent(name)}/scrub`,
      { method: "POST" }
    ),
  createDataset: (body: CreateDatasetRequest) =>
    request<ZfsDataset>("/api/datasets", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteDataset: (name: string) =>
    request<{ ok: boolean }>("/api/datasets", {
      method: "DELETE",
      body: JSON.stringify({ name }),
    }),
  getSnapshots: () => request<ZfsSnapshot[]>("/api/snapshots"),
  createSnapshot: (dataset: string, snap_name: string) =>
    request<ZfsSnapshot>("/api/snapshots", {
      method: "POST",
      body: JSON.stringify({ dataset, snap_name }),
    }),
  rollbackSnapshot: (full_name: string) =>
    request<{ ok: boolean }>("/api/snapshots/rollback", {
      method: "POST",
      body: JSON.stringify({ full_name }),
    }),
  deleteSnapshot: (full_name: string) =>
    request<{ ok: boolean }>("/api/snapshots", {
      method: "DELETE",
      body: JSON.stringify({ full_name }),
    }),

  // Protocols & RustFS (S3)
  getProtocols: () => request<ProtocolStatus>("/api/protocols"),
  disableLegacyProtocols: () =>
    request<{ actions: string[] }>("/api/protocols/disable-legacy", {
      method: "POST",
    }),
  controlRustFs: (action: "start" | "stop" | "restart") =>
    request<OkMessageResponse>(`/api/protocols/rustfs/${action}`, {
      method: "POST",
    }),
  getS3Config: () => request<S3Config>("/api/s3/config"),
  getS3Buckets: () => request<S3Bucket[]>("/api/s3/buckets"),
  createS3Bucket: (name: string) =>
    request<{ ok: boolean }>("/api/s3/buckets", {
      method: "POST",
      body: JSON.stringify({ name }),
    }),
  deleteS3Bucket: (name: string) =>
    request<{ ok: boolean }>(`/api/s3/buckets/${encodeURIComponent(name)}`, {
      method: "DELETE",
    }),
  getS3Objects: (bucket: string) =>
    request<S3ObjectEntry[]>(
      `/api/s3/buckets/${encodeURIComponent(bucket)}/objects`
    ),
  uploadS3Object: (
    bucket: string,
    payload: { key: string; content_b64: string; content_type?: string }
  ) =>
    request<{ ok: boolean }>(
      `/api/s3/buckets/${encodeURIComponent(bucket)}/objects`,
      {
        method: "POST",
        body: JSON.stringify(payload),
      }
    ),
  deleteS3Object: (bucket: string, key: string) =>
    request<{ ok: boolean }>(
      `/api/s3/buckets/${encodeURIComponent(bucket)}/objects`,
      {
        method: "DELETE",
        body: JSON.stringify({ key }),
      }
    ),
  presignS3Object: (bucket: string, key: string, expires_secs = 3600) =>
    request<{ url: string }>(
      `/api/s3/buckets/${encodeURIComponent(bucket)}/presign`,
      {
        method: "POST",
        body: JSON.stringify({ key, expires_secs }),
      }
    ),

  // WebDAV & AFS
  getWebDav: () => request<WebDavState>("/api/webdav/shares"),
  createWebDavShare: (body: {
    name: string;
    url_path: string;
    fs_path: string;
    dataset?: string;
    read_only: boolean;
  }) =>
    request<WebDavShare>("/api/webdav/shares", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteWebDavShare: (id: string) =>
    request<{ ok: boolean }>(`/api/webdav/shares/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }),
  createWebDavUser: (body: {
    username: string;
    password: string;
    read_only: boolean;
  }) =>
    request<{ ok: boolean }>("/api/webdav/users", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  getAfs: () => request<AfsStatus>("/api/afs"),
  updateAfs: (body: {
    enabled: boolean;
    cell_name: string;
    data_path: string;
  }) =>
    request<{ ok: boolean }>("/api/afs", {
      method: "PUT",
      body: JSON.stringify(body),
    }),

  // Key Vault
  getKeyVaultStatus: () => request<HardwareTokenStatus>("/api/keyvault/status"),
  enrollTpm2: () =>
    request<EnrollResponse>("/api/keyvault/enroll-tpm2", { method: "POST" }),
  enrollUsb: (body: {
    block_device: string;
    recovery_passphrase: string;
    combine_with_tpm2: boolean;
  }) =>
    request<EnrollResponse>("/api/keyvault/enroll-usb", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  unlockVolume: (target: string) =>
    request<OkMessageResponse>("/api/keyvault/unlock", {
      method: "POST",
      body: JSON.stringify({ target }),
    }),
  lockVolume: (target: string) =>
    request<OkMessageResponse>("/api/keyvault/lock", {
      method: "POST",
      body: JSON.stringify({ target }),
    }),
  getBootMigrationPlan: () =>
    request<BootMigrationPlan>("/api/keyvault/boot-migration/plan"),
  exportRecoveryKit: (passphrase: string) =>
    request<{ filename: string; kit_json: string }>(
      "/api/keyvault/recovery-kit",
      {
        method: "POST",
        body: JSON.stringify({ passphrase }),
      }
    ),

  // Entropy Wall (urandom.ssh + urandom.ai) & Post-Quantum OpenSSH
  getEntropyStatus: () => request<EntropyStatus>("/api/entropy/status"),
  generateEntropyPassphrase: (words = 6) =>
    request<EntropyPassphraseResponse>("/api/entropy/passphrase", {
      method: "POST",
      body: JSON.stringify({ words }),
    }),
  reseedKernelEntropy: () =>
    request<{ ok: boolean; bytes_fed: number; message: string }>(
      "/api/entropy/reseed-kernel",
      { method: "POST" }
    ),
  hardenSshPq: () =>
    request<{ ok: boolean; ssh_pq: SshPqStatus; message: string }>(
      "/api/entropy/harden-ssh",
      { method: "POST" }
    ),

  // App Store (Packaged One-Click Apps)
  getApps: () => request<{ apps: AppPackage[] }>("/api/apps"),
  installApp: (
    id: string,
    opts?: {
      bucket_name?: string;
      git_port?: number;
      api_port?: number;
      create_on_push?: boolean;
    }
  ) =>
    request<AppActionResponse>(`/api/apps/${encodeURIComponent(id)}/install`, {
      method: "POST",
      body: JSON.stringify(opts ?? {}),
    }),
  controlApp: (id: string, action: "start" | "stop" | "restart") =>
    request<AppActionResponse>(`/api/apps/${encodeURIComponent(id)}/control`, {
      method: "POST",
      body: JSON.stringify({ action }),
    }),
  uninstallApp: (id: string, purge_data = false) =>
    request<AppActionResponse>(
      `/api/apps/${encodeURIComponent(id)}/uninstall`,
      {
        method: "POST",
        body: JSON.stringify({ purge_data }),
      }
    ),
  getAppLogs: (id: string) =>
    request<{ app_id: string; logs: string }>(
      `/api/apps/${encodeURIComponent(id)}/logs`
    ),

  // Git Forge (Enroute S3 Git Server Management UI)
  getForgeStatus: () => request<ForgeStatus>("/api/forge/status"),
  getForgeRepos: () =>
    request<{ running: boolean; repos: ForgeRepoSummary[] }>(
      "/api/forge/repos"
    ),
  createForgeRepo: (body: {
    key: string;
    description?: string;
    default_branch?: string;
    init_readme?: boolean;
  }) =>
    request<{
      ok: boolean;
      key: string;
      default_branch: string;
      clone_url: string;
    }>("/api/forge/repos", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteForgeRepo: (repo: string) =>
    request<{ ok: boolean; deleted: string }>(
      `/api/forge/repo?repo=${encodeURIComponent(repo)}`,
      { method: "DELETE" }
    ),
  getForgeRepoOverview: (repo: string, ref?: string, path?: string) => {
    const params = new URLSearchParams({ repo });
    if (ref) params.set("ref", ref);
    if (path) params.set("path", path);
    return request<ForgeRepoOverview>(
      `/api/forge/repo/overview?${params.toString()}`
    );
  },
  getForgeRepoBlob: (repo: string, ref: string, path: string) => {
    const params = new URLSearchParams({ repo, ref, path });
    return request<ForgeBlobResponse>(
      `/api/forge/repo/blob?${params.toString()}`
    );
  },
  commitForgeFile: (body: {
    repo: string;
    branch: string;
    path: string;
    content: string;
    message: string;
    author?: string;
  }) =>
    request<{ ok: boolean; repo: string; branch: string; path: string }>(
      "/api/forge/repo/commit",
      {
        method: "POST",
        body: JSON.stringify(body),
      }
    ),

  // Alerts
  getAlerts: () => request<Alert[]>("/api/alerts"),
  ackAlert: (id: string) =>
    request<{ ok: boolean }>(`/api/alerts/${encodeURIComponent(id)}/ack`, {
      method: "POST",
    }),

  // Agent & MCP
  getAgentInfo: () => request<AgentInfo>("/api/agent/info"),
  selectAgent: (agent: string) =>
    request<{ ok: boolean }>("/api/agent/select", {
      method: "POST",
      body: JSON.stringify({ agent }),
    }),
  agentChat: (body: AgentChatRequest) =>
    request<AgentChatResponse>("/api/agent/chat", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  getMcpInfo: () => request<McpInfo>("/api/mcp/info"),

  // Config Backup & Restore
  exportConfig: (format: BackupFormat, passphrase?: string) =>
    request<BackupBundle>("/api/config/export", {
      method: "POST",
      body: JSON.stringify({
        format,
        ...(passphrase ? { passphrase } : {}),
      }),
    }),
  restoreConfig: (
    bundle: BackupBundle,
    dry_run: boolean,
    passphrase?: string
  ) =>
    request<ConfigRestoreResponse>("/api/config/restore", {
      method: "POST",
      body: JSON.stringify({
        bundle,
        dry_run,
        ...(passphrase ? { passphrase } : {}),
      }),
    }),
};

export interface EventStreamHandlers {
  onTelemetry?: (t: SystemTelemetry) => void;
  onAlert?: (a: Alert) => void;
  onStatusChange?: (connected: boolean) => void;
}

export function subscribeEvents(handlers: EventStreamHandlers): () => void {
  const es = new EventSource(`${BASE_URL}/api/events`);

  es.onopen = () => {
    handlers.onStatusChange?.(true);
  };

  es.onerror = () => {
    handlers.onStatusChange?.(false);
  };

  es.addEventListener("telemetry", (ev: MessageEvent) => {
    try {
      const parsed = JSON.parse(ev.data) as SystemTelemetry;
      handlers.onTelemetry?.(parsed);
    } catch {
      // ignore malformed frame
    }
  });

  es.addEventListener("alert", (ev: MessageEvent) => {
    try {
      const parsed = JSON.parse(ev.data) as Alert;
      handlers.onAlert?.(parsed);
    } catch {
      // ignore malformed frame
    }
  });

  es.onmessage = (ev: MessageEvent) => {
    try {
      const parsed = JSON.parse(ev.data) as Record<string, unknown>;
      if ("hostname" in parsed && "mem_total_bytes" in parsed) {
        handlers.onTelemetry?.(parsed as unknown as SystemTelemetry);
      } else if ("severity" in parsed && "code" in parsed) {
        handlers.onAlert?.(parsed as unknown as Alert);
      }
    } catch {
      // ignore heartbeat/non-json
    }
  };

  return () => {
    es.close();
  };
}
