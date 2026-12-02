use anyhow::{anyhow, Result};
use async_trait::async_trait;
use clusternas_core::{
    Alert, AlertEngine, BackupBundle, CreateDatasetRequest, DiskInfo, HardwareTokenStatus,
    ProtocolStatus, S3Bucket, SystemTelemetry, WebDavShare, ZfsDataset, ZfsPool, ZfsSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::RwLock;

pub const MCP_PROTOCOL_LATEST: &str = "2025-03-26";
pub const MCP_PROTOCOL_PREVIOUS: &str = "2024-11-05";
pub const MCP_PROTOCOL_VERSIONS: &[&str] = &[MCP_PROTOCOL_LATEST, MCP_PROTOCOL_PREVIOUS];

pub const RESOURCE_METRICS_SYSTEM: &str = "nas://metrics/system";
pub const RESOURCE_STORAGE_DISKS: &str = "nas://storage/disks";
pub const RESOURCE_STORAGE_POOLS: &str = "nas://storage/pools";
pub const RESOURCE_SHARING_PROTOCOLS: &str = "nas://sharing/protocols";
pub const RESOURCE_SECURITY_TOKEN: &str = "nas://security/token";
pub const RESOURCE_ALERTS_ACTIVE: &str = "nas://alerts/active";

pub const JSONRPC_PARSE_ERROR: i64 = -32700;
pub const JSONRPC_INVALID_REQUEST: i64 = -32600;
pub const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
pub const JSONRPC_INVALID_PARAMS: i64 = -32602;
pub const JSONRPC_INTERNAL_ERROR: i64 = -32603;
pub const MCP_RESOURCE_NOT_FOUND: i64 = -32002;

/// Backend abstraction implemented by `clusternas-server` to expose live NAS state
/// and operations to the MCP server without coupling `clusternas-mcp` to OS/sys crates.
#[async_trait]
pub trait McpDataProvider: Send + Sync {
    async fn telemetry(&self) -> Result<SystemTelemetry>;
    async fn list_disks(&self) -> Result<Vec<DiskInfo>>;
    async fn list_pools(&self) -> Result<Vec<ZfsPool>>;
    async fn create_dataset(&self, req: CreateDatasetRequest) -> Result<ZfsDataset>;
    async fn create_snapshot(&self, dataset: &str, snap_name: &str) -> Result<ZfsSnapshot>;
    async fn trigger_scrub(&self, pool: &str) -> Result<String>;
    async fn protocol_status(&self) -> Result<ProtocolStatus>;
    async fn list_s3_buckets(&self) -> Result<Vec<S3Bucket>>;
    async fn create_s3_bucket(&self, name: &str) -> Result<()>;
    async fn list_webdav_shares(&self) -> Result<Vec<WebDavShare>>;
    async fn token_status(&self) -> Result<HardwareTokenStatus>;
    async fn list_alerts(&self) -> Result<Vec<Alert>>;
    async fn acknowledge_alert(&self, id: &str) -> Result<bool>;
    async fn export_redacted_config(&self) -> Result<BackupBundle>;
    fn alert_engine(&self) -> AlertEngine;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcResponse {
    pub fn ok(id: Option<Value>, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Option<Value>, code: i64, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
                data,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolAnnotations {
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub idempotent_hint: bool,
    pub open_world_hint: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotations: Option<McpToolAnnotations>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub description: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpInfo {
    pub server_name: String,
    pub server_version: String,
    pub protocol_versions: Vec<String>,
    pub tools: Vec<McpTool>,
    pub resources: Vec<McpResource>,
    pub subscribed_resources: Vec<String>,
    pub sse_subscribers: usize,
    pub active_subscribers: usize,
}

/// RAII guard that decrements the active SSE subscriber counter when dropped.
pub struct SseSubscriberGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for SseSubscriberGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct McpServer {
    provider: Arc<dyn McpDataProvider>,
    subscriptions: Arc<RwLock<HashMap<String, usize>>>,
    sse_subscribers: Arc<AtomicUsize>,
}

impl McpServer {
    pub fn new(provider: Arc<dyn McpDataProvider>) -> Self {
        Self {
            provider,
            subscriptions: Arc::new(RwLock::new(HashMap::new())),
            sse_subscribers: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn alert_engine(&self) -> AlertEngine {
        self.provider.alert_engine()
    }

    pub fn register_sse_subscriber(&self) -> SseSubscriberGuard {
        self.sse_subscribers.fetch_add(1, Ordering::SeqCst);
        SseSubscriberGuard {
            counter: Arc::clone(&self.sse_subscribers),
        }
    }

    pub fn sse_subscriber_count(&self) -> usize {
        self.sse_subscribers.load(Ordering::SeqCst)
    }

    pub async fn subscribed_uris(&self) -> Vec<String> {
        let guard = self.subscriptions.read().await;
        let mut uris: Vec<String> = guard.keys().cloned().collect();
        uris.sort();
        uris
    }

    pub async fn active_subscribers(&self) -> usize {
        let resource_subs: usize = self.subscriptions.read().await.values().sum();
        self.sse_subscriber_count() + resource_subs
    }

    pub async fn info(&self) -> McpInfo {
        let subscribed_resources = self.subscribed_uris().await;
        let sse_subscribers = self.sse_subscriber_count();
        let active_subscribers = self.active_subscribers().await;
        McpInfo {
            server_name: "clusternas-mcp".to_string(),
            server_version: env!("CARGO_PKG_VERSION").to_string(),
            protocol_versions: MCP_PROTOCOL_VERSIONS
                .iter()
                .map(|v| (*v).to_string())
                .collect(),
            tools: self.list_tools(),
            resources: self.list_resources(),
            subscribed_resources,
            sse_subscribers,
            active_subscribers,
        }
    }

    pub fn list_tools(&self) -> Vec<McpTool> {
        let ro = Some(McpToolAnnotations {
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        });
        let mutating = Some(McpToolAnnotations {
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        });
        let mutating_idempotent = Some(McpToolAnnotations {
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        });

        vec![
            McpTool {
                name: "get_system_telemetry".to_string(),
                description: "Get live ClusterNAS host telemetry including CPU, memory, ZFS ARC usage, load average, uptime, and network interfaces.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "list_disks".to_string(),
                description: "List all physical disks, partitions, assigned roles, and SMART health telemetry.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "list_zfs_pools".to_string(),
                description: "List all ZFS storage pools with health, capacity, fragmentation, vdev topology, encryption status, and datasets.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "create_zfs_dataset".to_string(),
                description: "Create a new ZFS dataset on an existing pool with optional compression, quota, recordsize, mountpoint, and hardware-token encryption.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Full ZFS dataset name including pool prefix, e.g. 'tank/backups'."
                        },
                        "compression": {
                            "type": "string",
                            "description": "Optional ZFS compression algorithm (e.g. 'lz4', 'zstd', 'off')."
                        },
                        "quota": {
                            "type": "string",
                            "description": "Optional dataset quota (e.g. '500G', '2T', 'none')."
                        },
                        "recordsize": {
                            "type": "string",
                            "description": "Optional ZFS recordsize (e.g. '128K', '1M')."
                        },
                        "mountpoint": {
                            "type": "string",
                            "description": "Optional mountpoint path (e.g. '/tank/backups')."
                        },
                        "encrypt_with_token": {
                            "type": "boolean",
                            "description": "Whether to enable native ZFS AES-256-GCM encryption backed by the ClusterNAS hardware token vault.",
                            "default": false
                        }
                    },
                    "required": ["name"],
                    "additionalProperties": false
                }),
                annotations: mutating.clone(),
            },
            McpTool {
                name: "create_zfs_snapshot".to_string(),
                description: "Create a point-in-time ZFS snapshot of a dataset (produces '<dataset>@<snap_name>').".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "dataset": {
                            "type": "string",
                            "description": "Target ZFS dataset name, e.g. 'tank/data'."
                        },
                        "snap_name": {
                            "type": "string",
                            "description": "Snapshot suffix name (without '@'), e.g. 'pre-upgrade-2026'."
                        }
                    },
                    "required": ["dataset", "snap_name"],
                    "additionalProperties": false
                }),
                annotations: mutating.clone(),
            },
            McpTool {
                name: "trigger_zfs_scrub".to_string(),
                description: "Start a ZFS data integrity scrub on the specified storage pool.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "pool": {
                            "type": "string",
                            "description": "ZFS pool name to scrub, e.g. 'tank'."
                        }
                    },
                    "required": ["pool"],
                    "additionalProperties": false
                }),
                annotations: mutating_idempotent.clone(),
            },
            McpTool {
                name: "get_protocol_status".to_string(),
                description: "Get status of ClusterNAS sharing protocols (RustFS S3, WebDAV, AFS) and confirm legacy SMB/NFS are disabled.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "list_s3_buckets".to_string(),
                description: "List S3 object storage buckets hosted on RustFS.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "create_s3_bucket".to_string(),
                description: "Create a new S3 bucket on RustFS.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "DNS-compliant lowercase S3 bucket name (3-63 chars)."
                        }
                    },
                    "required": ["name"],
                    "additionalProperties": false
                }),
                annotations: mutating,
            },
            McpTool {
                name: "list_webdav_shares".to_string(),
                description: "List configured WebDAV shares, URL paths, backing filesystem/dataset paths, and access controls.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "get_hardware_token_status".to_string(),
                description: "Get Hardware Token Key Vault status including TPM 2.0, attached USB key tokens, enrolled encrypted volumes, and boot GELI status.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "list_alerts".to_string(),
                description: "List ClusterNAS system, storage, SMART, protocol, and security alerts.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "only_unacknowledged": {
                            "type": "boolean",
                            "description": "When true, return only alerts that have not been acknowledged.",
                            "default": false
                        }
                    },
                    "additionalProperties": false
                }),
                annotations: ro.clone(),
            },
            McpTool {
                name: "acknowledge_alert".to_string(),
                description: "Acknowledge a ClusterNAS alert by its UUID.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "UUID of the alert to acknowledge."
                        }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }),
                annotations: mutating_idempotent,
            },
            McpTool {
                name: "export_redacted_config".to_string(),
                description: "Export a secret-redacted ClusterNAS configuration backup bundle safe for auditing or version control.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
                annotations: ro,
            },
        ]
    }

    pub fn list_resources(&self) -> Vec<McpResource> {
        vec![
            McpResource {
                uri: RESOURCE_METRICS_SYSTEM.to_string(),
                name: "System Telemetry".to_string(),
                description: "Live CPU, memory, ZFS ARC, load average, uptime, and network interface metrics.".to_string(),
                mime_type: "application/json".to_string(),
            },
            McpResource {
                uri: RESOURCE_STORAGE_DISKS.to_string(),
                name: "Physical Disks".to_string(),
                description: "Physical storage devices, GPT partitions, roles, and SMART health.".to_string(),
                mime_type: "application/json".to_string(),
            },
            McpResource {
                uri: RESOURCE_STORAGE_POOLS.to_string(),
                name: "ZFS Pools".to_string(),
                description: "ZFS pools, vdev topologies, capacity, encryption state, and datasets.".to_string(),
                mime_type: "application/json".to_string(),
            },
            McpResource {
                uri: RESOURCE_SHARING_PROTOCOLS.to_string(),
                name: "Sharing Protocols".to_string(),
                description: "Status of RustFS S3, WebDAV, AFS, and disabled legacy SMB/NFS services.".to_string(),
                mime_type: "application/json".to_string(),
            },
            McpResource {
                uri: RESOURCE_SECURITY_TOKEN.to_string(),
                name: "Hardware Token Vault".to_string(),
                description: "TPM 2.0, USB hardware tokens, enrolled volume keys, and boot GELI status.".to_string(),
                mime_type: "application/json".to_string(),
            },
            McpResource {
                uri: RESOURCE_ALERTS_ACTIVE.to_string(),
                name: "Active Alerts".to_string(),
                description: "ClusterNAS alerts covering pool health, capacity, SMART, tokens, and protocol policy.".to_string(),
                mime_type: "application/json".to_string(),
            },
        ]
    }

    /// Handle either a single JSON-RPC 2.0 request object or a batch array of requests.
    /// Returns `None` when all messages in the payload are notifications.
    pub async fn handle_json(&self, payload: Value) -> Option<Value> {
        match payload {
            Value::Array(items) => {
                if items.is_empty() {
                    return Some(
                        serde_json::to_value(JsonRpcResponse::err(
                            None,
                            JSONRPC_INVALID_REQUEST,
                            "Invalid Request: empty batch",
                            None,
                        ))
                        .unwrap_or(Value::Null),
                    );
                }
                let mut responses = Vec::new();
                for item in items {
                    match serde_json::from_value::<JsonRpcRequest>(item) {
                        Ok(req) => {
                            if let Some(resp) = self.handle_request(req).await {
                                responses.push(serde_json::to_value(resp).unwrap_or(Value::Null));
                            }
                        }
                        Err(e) => {
                            responses.push(
                                serde_json::to_value(JsonRpcResponse::err(
                                    None,
                                    JSONRPC_INVALID_REQUEST,
                                    format!("Invalid Request: {e}"),
                                    None,
                                ))
                                .unwrap_or(Value::Null),
                            );
                        }
                    }
                }
                if responses.is_empty() {
                    None
                } else {
                    Some(Value::Array(responses))
                }
            }
            other => match serde_json::from_value::<JsonRpcRequest>(other) {
                Ok(req) => self
                    .handle_request(req)
                    .await
                    .and_then(|r| serde_json::to_value(r).ok()),
                Err(e) => Some(
                    serde_json::to_value(JsonRpcResponse::err(
                        None,
                        JSONRPC_INVALID_REQUEST,
                        format!("Invalid Request: {e}"),
                        None,
                    ))
                    .unwrap_or(Value::Null),
                ),
            },
        }
    }

    /// Handle a single parsed JSON-RPC 2.0 request. Returns `None` for notifications.
    pub async fn handle_request(&self, req: JsonRpcRequest) -> Option<JsonRpcResponse> {
        if req.jsonrpc != "2.0" {
            return Some(JsonRpcResponse::err(
                req.id,
                JSONRPC_INVALID_REQUEST,
                format!("Unsupported jsonrpc version '{}', expected '2.0'", req.jsonrpc),
                None,
            ));
        }

        let is_notification = req.id.is_none();

        match req.method.as_str() {
            "initialize" => {
                let requested = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(Value::as_str);
                let negotiated = match requested {
                    Some(v) if v == MCP_PROTOCOL_PREVIOUS => MCP_PROTOCOL_PREVIOUS,
                    _ => MCP_PROTOCOL_LATEST,
                };
                Some(JsonRpcResponse::ok(
                    req.id,
                    json!({
                        "protocolVersion": negotiated,
                        "capabilities": {
                            "tools": { "listChanged": false },
                            "resources": {
                                "subscribe": true,
                                "listChanged": false
                            }
                        },
                        "serverInfo": {
                            "name": "clusternas-mcp",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": "ClusterNAS MCP server for inspecting and managing FreeBSD ZFS storage, RustFS S3, WebDAV shares, hardware token encryption, host telemetry, and alerts."
                    }),
                ))
            }
            "notifications/initialized" => {
                if is_notification {
                    None
                } else {
                    Some(JsonRpcResponse::ok(req.id, json!({})))
                }
            }
            method if method.starts_with("notifications/") => {
                if is_notification {
                    None
                } else {
                    Some(JsonRpcResponse::ok(req.id, json!({})))
                }
            }
            "ping" => Some(JsonRpcResponse::ok(req.id, json!({}))),
            "tools/list" => Some(JsonRpcResponse::ok(
                req.id,
                json!({ "tools": self.list_tools() }),
            )),
            "tools/call" => Some(self.handle_tools_call(req.id, req.params).await),
            "resources/list" => Some(JsonRpcResponse::ok(
                req.id,
                json!({ "resources": self.list_resources() }),
            )),
            "resources/read" => Some(self.handle_resources_read(req.id, req.params).await),
            "resources/subscribe" => Some(self.handle_resources_subscribe(req.id, req.params).await),
            "resources/unsubscribe" => {
                Some(self.handle_resources_unsubscribe(req.id, req.params).await)
            }
            other => {
                if is_notification {
                    None
                } else {
                    Some(JsonRpcResponse::err(
                        req.id,
                        JSONRPC_METHOD_NOT_FOUND,
                        format!("Method not found: {other}"),
                        None,
                    ))
                }
            }
        }
    }

    async fn handle_tools_call(&self, id: Option<Value>, params: Option<Value>) -> JsonRpcResponse {
        let Some(params) = params else {
            return JsonRpcResponse::err(
                id,
                JSONRPC_INVALID_PARAMS,
                "Missing params for tools/call",
                None,
            );
        };
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return JsonRpcResponse::err(
                id,
                JSONRPC_INVALID_PARAMS,
                "Missing required string field 'name' in tools/call params",
                None,
            );
        };
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        if !self.is_known_tool(name) {
            return JsonRpcResponse::err(
                id,
                JSONRPC_INVALID_PARAMS,
                format!("Unknown tool: {name}"),
                None,
            );
        }

        match self.execute_tool(name, &arguments).await {
            Ok(value) => {
                let text = serde_json::to_string_pretty(&value)
                    .unwrap_or_else(|_| value.to_string());
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "content": [
                            {
                                "type": "text",
                                "text": text
                            }
                        ],
                        "isError": false
                    }),
                )
            }
            Err(ToolExecError::InvalidParams(msg)) => {
                JsonRpcResponse::err(id, JSONRPC_INVALID_PARAMS, msg, None)
            }
            Err(ToolExecError::Execution(err)) => JsonRpcResponse::ok(
                id,
                json!({
                    "content": [
                        {
                            "type": "text",
                            "text": format!("Error executing tool '{name}': {err}")
                        }
                    ],
                    "isError": true
                }),
            ),
        }
    }

    /// Direct in-process tool execution helper for the built-in ClusterNAS agent.
    pub async fn call_tool_direct(&self, name: &str, arguments: Value) -> Result<Value> {
        if !self.is_known_tool(name) {
            return Err(anyhow!("Unknown tool: {name}"));
        }
        match self.execute_tool(name, &arguments).await {
            Ok(v) => Ok(v),
            Err(ToolExecError::InvalidParams(msg)) => Err(anyhow!("Invalid parameters: {msg}")),
            Err(ToolExecError::Execution(err)) => Err(err),
        }
    }

    fn is_known_tool(&self, name: &str) -> bool {
        matches!(
            name,
            "get_system_telemetry"
                | "list_disks"
                | "list_zfs_pools"
                | "create_zfs_dataset"
                | "create_zfs_snapshot"
                | "trigger_zfs_scrub"
                | "get_protocol_status"
                | "list_s3_buckets"
                | "create_s3_bucket"
                | "list_webdav_shares"
                | "get_hardware_token_status"
                | "list_alerts"
                | "acknowledge_alert"
                | "export_redacted_config"
        )
    }

    async fn execute_tool(&self, name: &str, args: &Value) -> std::result::Result<Value, ToolExecError> {
        match name {
            "get_system_telemetry" => {
                let data = self.provider.telemetry().await.map_err(ToolExecError::Execution)?;
                serde_json::to_value(data).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "list_disks" => {
                let data = self.provider.list_disks().await.map_err(ToolExecError::Execution)?;
                serde_json::to_value(data).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "list_zfs_pools" => {
                let data = self.provider.list_pools().await.map_err(ToolExecError::Execution)?;
                serde_json::to_value(data).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "create_zfs_dataset" => {
                let ds_name = required_str(args, "name")?;
                let req = CreateDatasetRequest {
                    name: ds_name,
                    compression: optional_str(args, "compression"),
                    quota: optional_str(args, "quota"),
                    recordsize: optional_str(args, "recordsize"),
                    mountpoint: optional_str(args, "mountpoint"),
                    encrypt_with_token: args
                        .get("encrypt_with_token")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                let ds = self
                    .provider
                    .create_dataset(req)
                    .await
                    .map_err(ToolExecError::Execution)?;
                serde_json::to_value(ds).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "create_zfs_snapshot" => {
                let dataset = required_str(args, "dataset")?;
                let snap_name = required_str(args, "snap_name")?;
                let snap = self
                    .provider
                    .create_snapshot(&dataset, &snap_name)
                    .await
                    .map_err(ToolExecError::Execution)?;
                serde_json::to_value(snap).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "trigger_zfs_scrub" => {
                let pool = required_str(args, "pool")?;
                let status = self
                    .provider
                    .trigger_scrub(&pool)
                    .await
                    .map_err(ToolExecError::Execution)?;
                Ok(json!({ "pool": pool, "status": status }))
            }
            "get_protocol_status" => {
                let data = self
                    .provider
                    .protocol_status()
                    .await
                    .map_err(ToolExecError::Execution)?;
                serde_json::to_value(data).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "list_s3_buckets" => {
                let data = self
                    .provider
                    .list_s3_buckets()
                    .await
                    .map_err(ToolExecError::Execution)?;
                serde_json::to_value(data).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "create_s3_bucket" => {
                let bucket_name = required_str(args, "name")?;
                crate::s3::validate_bucket_name(&bucket_name)
                    .map_err(|e| ToolExecError::InvalidParams(e.to_string()))?;
                self.provider
                    .create_s3_bucket(&bucket_name)
                    .await
                    .map_err(ToolExecError::Execution)?;
                Ok(json!({ "created": true, "bucket": bucket_name }))
            }
            "list_webdav_shares" => {
                let data = self
                    .provider
                    .list_webdav_shares()
                    .await
                    .map_err(ToolExecError::Execution)?;
                serde_json::to_value(data).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "get_hardware_token_status" => {
                let data = self
                    .provider
                    .token_status()
                    .await
                    .map_err(ToolExecError::Execution)?;
                serde_json::to_value(data).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "list_alerts" => {
                let only_unack = args
                    .get("only_unacknowledged")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let mut alerts = self
                    .provider
                    .list_alerts()
                    .await
                    .map_err(ToolExecError::Execution)?;
                if only_unack {
                    alerts.retain(|a| !a.acknowledged);
                }
                serde_json::to_value(alerts).map_err(|e| ToolExecError::Execution(e.into()))
            }
            "acknowledge_alert" => {
                let alert_id = required_str(args, "id")?;
                let acknowledged = self
                    .provider
                    .acknowledge_alert(&alert_id)
                    .await
                    .map_err(ToolExecError::Execution)?;
                Ok(json!({ "id": alert_id, "acknowledged": acknowledged }))
            }
            "export_redacted_config" => {
                let bundle = self
                    .provider
                    .export_redacted_config()
                    .await
                    .map_err(ToolExecError::Execution)?;
                serde_json::to_value(bundle).map_err(|e| ToolExecError::Execution(e.into()))
            }
            _ => Err(ToolExecError::InvalidParams(format!("Unknown tool: {name}"))),
        }
    }

    async fn handle_resources_read(
        &self,
        id: Option<Value>,
        params: Option<Value>,
    ) -> JsonRpcResponse {
        let Some(uri) = params
            .as_ref()
            .and_then(|p| p.get("uri"))
            .and_then(Value::as_str)
        else {
            return JsonRpcResponse::err(
                id,
                JSONRPC_INVALID_PARAMS,
                "Missing required string field 'uri' in resources/read params",
                None,
            );
        };

        let payload_res: Result<Value> = match uri {
            RESOURCE_METRICS_SYSTEM => self
                .provider
                .telemetry()
                .await
                .and_then(|v| Ok(serde_json::to_value(v)?)),
            RESOURCE_STORAGE_DISKS => self
                .provider
                .list_disks()
                .await
                .and_then(|v| Ok(serde_json::to_value(v)?)),
            RESOURCE_STORAGE_POOLS => self
                .provider
                .list_pools()
                .await
                .and_then(|v| Ok(serde_json::to_value(v)?)),
            RESOURCE_SHARING_PROTOCOLS => self
                .provider
                .protocol_status()
                .await
                .and_then(|v| Ok(serde_json::to_value(v)?)),
            RESOURCE_SECURITY_TOKEN => self
                .provider
                .token_status()
                .await
                .and_then(|v| Ok(serde_json::to_value(v)?)),
            RESOURCE_ALERTS_ACTIVE => self
                .provider
                .list_alerts()
                .await
                .and_then(|v| Ok(serde_json::to_value(v)?)),
            _ => {
                return JsonRpcResponse::err(
                    id,
                    MCP_RESOURCE_NOT_FOUND,
                    format!("Resource not found: {uri}"),
                    Some(json!({ "uri": uri })),
                );
            }
        };

        match payload_res {
            Ok(val) => {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "contents": [
                            {
                                "uri": uri,
                                "mimeType": "application/json",
                                "text": text
                            }
                        ]
                    }),
                )
            }
            Err(err) => JsonRpcResponse::err(
                id,
                JSONRPC_INTERNAL_ERROR,
                format!("Failed to read resource '{uri}': {err}"),
                None,
            ),
        }
    }

    async fn handle_resources_subscribe(
        &self,
        id: Option<Value>,
        params: Option<Value>,
    ) -> JsonRpcResponse {
        let Some(uri) = params
            .as_ref()
            .and_then(|p| p.get("uri"))
            .and_then(Value::as_str)
        else {
            return JsonRpcResponse::err(
                id,
                JSONRPC_INVALID_PARAMS,
                "Missing required string field 'uri' in resources/subscribe params",
                None,
            );
        };
        if !is_known_resource(uri) {
            return JsonRpcResponse::err(
                id,
                MCP_RESOURCE_NOT_FOUND,
                format!("Resource not found: {uri}"),
                Some(json!({ "uri": uri })),
            );
        }

        let mut guard = self.subscriptions.write().await;
        *guard.entry(uri.to_string()).or_insert(0) += 1;
        drop(guard);

        JsonRpcResponse::ok(id, json!({}))
    }

    async fn handle_resources_unsubscribe(
        &self,
        id: Option<Value>,
        params: Option<Value>,
    ) -> JsonRpcResponse {
        let Some(uri) = params
            .as_ref()
            .and_then(|p| p.get("uri"))
            .and_then(Value::as_str)
        else {
            return JsonRpcResponse::err(
                id,
                JSONRPC_INVALID_PARAMS,
                "Missing required string field 'uri' in resources/unsubscribe params",
                None,
            );
        };
        if !is_known_resource(uri) {
            return JsonRpcResponse::err(
                id,
                MCP_RESOURCE_NOT_FOUND,
                format!("Resource not found: {uri}"),
                Some(json!({ "uri": uri })),
            );
        }

        let mut guard = self.subscriptions.write().await;
        if let Some(count) = guard.get_mut(uri) {
            if *count <= 1 {
                guard.remove(uri);
            } else {
                *count -= 1;
            }
        }
        drop(guard);

        JsonRpcResponse::ok(id, json!({}))
    }
}

enum ToolExecError {
    InvalidParams(String),
    Execution(anyhow::Error),
}

fn required_str(args: &Value, field: &str) -> std::result::Result<String, ToolExecError> {
    let val = args
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ToolExecError::InvalidParams(format!("Missing required non-empty string field '{field}'"))
        })?;
    Ok(val.to_string())
}

fn optional_str(args: &Value, field: &str) -> Option<String> {
    args.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub(crate) fn is_known_resource(uri: &str) -> bool {
    matches!(
        uri,
        RESOURCE_METRICS_SYSTEM
            | RESOURCE_STORAGE_DISKS
            | RESOURCE_STORAGE_POOLS
            | RESOURCE_SHARING_PROTOCOLS
            | RESOURCE_SECURITY_TOKEN
            | RESOURCE_ALERTS_ACTIVE
    )
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use chrono::Utc;
    use clusternas_core::{
        AlertSeverity, BootGeliStatus, ClusterConfig, DiskMediaType, DiskRole, ServiceState,
        VaultBackend,
    };

    pub struct MockDataProvider {
        pub alerts: AlertEngine,
        pub buckets: RwLock<Vec<S3Bucket>>,
    }

    impl MockDataProvider {
        pub fn new() -> Self {
            Self {
                alerts: AlertEngine::new(),
                buckets: RwLock::new(vec![S3Bucket {
                    name: "backups".to_string(),
                    created_at: Some("2026-01-01T00:00:00Z".to_string()),
                    object_count: 12,
                    size_bytes: 4096,
                    dataset_path: Some("tank/s3/backups".to_string()),
                }]),
            }
        }
    }

    #[async_trait]
    impl McpDataProvider for MockDataProvider {
        async fn telemetry(&self) -> Result<SystemTelemetry> {
            Ok(SystemTelemetry {
                hostname: "nas-node-01".to_string(),
                os_version: "FreeBSD 14.2-RELEASE".to_string(),
                uptime_seconds: 86400,
                cpu_model: "AMD EPYC 7313P".to_string(),
                cpu_cores: 16,
                cpu_usage_pct: 12.5,
                load_avg: [0.42, 0.38, 0.31],
                mem_total_bytes: 68_719_476_736,
                mem_used_bytes: 24_000_000_000,
                mem_arc_bytes: 16_000_000_000,
                interfaces: vec![],
                collected_at: Utc::now(),
            })
        }

        async fn list_disks(&self) -> Result<Vec<DiskInfo>> {
            Ok(vec![DiskInfo {
                device: "nvd0".to_string(),
                descr: "NVMe SSD".to_string(),
                serial: "S123456".to_string(),
                mediasize_bytes: 2_000_000_000_000,
                sectorsize: 4096,
                rotation_rate: 0,
                media_type: DiskMediaType::Nvme,
                role: DiskRole::PoolMember,
                pool: Some("tank".to_string()),
                partitions: vec![],
                smart: None,
            }])
        }

        async fn list_pools(&self) -> Result<Vec<ZfsPool>> {
            Ok(vec![ZfsPool {
                name: "tank".to_string(),
                health: "ONLINE".to_string(),
                size_bytes: 4_000_000_000_000,
                alloc_bytes: 1_000_000_000_000,
                free_bytes: 3_000_000_000_000,
                frag_pct: 4,
                cap_pct: 25,
                dedup: "1.00x".to_string(),
                encrypted: true,
                key_status: Some("available".to_string()),
                scan_summary: None,
                vdevs: vec![],
                datasets: vec![],
            }])
        }

        async fn create_dataset(&self, req: CreateDatasetRequest) -> Result<ZfsDataset> {
            Ok(ZfsDataset {
                name: req.name.clone(),
                used_bytes: 0,
                avail_bytes: 3_000_000_000_000,
                refer_bytes: 96 * 1024,
                mountpoint: req.mountpoint.unwrap_or_else(|| format!("/{}", req.name)),
                compression: req.compression.unwrap_or_else(|| "lz4".to_string()),
                quota: req.quota,
                encryption: if req.encrypt_with_token {
                    "aes-256-gcm".to_string()
                } else {
                    "off".to_string()
                },
                key_status: if req.encrypt_with_token {
                    "available".to_string()
                } else {
                    "none".to_string()
                },
                key_location: "none".to_string(),
                mounted: true,
            })
        }

        async fn create_snapshot(&self, dataset: &str, snap_name: &str) -> Result<ZfsSnapshot> {
            Ok(ZfsSnapshot {
                full_name: format!("{dataset}@{snap_name}"),
                dataset: dataset.to_string(),
                snap_name: snap_name.to_string(),
                used_bytes: 0,
                refer_bytes: 1024,
                creation: "2026-11-29T00:00:00Z".to_string(),
            })
        }

        async fn trigger_scrub(&self, pool: &str) -> Result<String> {
            Ok(format!("scrub started on pool '{pool}'"))
        }

        async fn protocol_status(&self) -> Result<ProtocolStatus> {
            let svc = |name: &str, running: bool| ServiceState {
                name: name.to_string(),
                installed: true,
                enabled: running,
                running,
                endpoint: None,
                version: Some("1.0.0".to_string()),
                details: "ok".to_string(),
            };
            Ok(ProtocolStatus {
                rustfs: svc("rustfs", true),
                webdav: svc("webdav", true),
                afs: svc("afs", false),
                smb_disabled: true,
                nfs_disabled: true,
            })
        }

        async fn list_s3_buckets(&self) -> Result<Vec<S3Bucket>> {
            Ok(self.buckets.read().await.clone())
        }

        async fn create_s3_bucket(&self, name: &str) -> Result<()> {
            self.buckets.write().await.push(S3Bucket {
                name: name.to_string(),
                created_at: Some(Utc::now().to_rfc3339()),
                object_count: 0,
                size_bytes: 0,
                dataset_path: None,
            });
            Ok(())
        }

        async fn list_webdav_shares(&self) -> Result<Vec<WebDavShare>> {
            Ok(vec![WebDavShare {
                id: "share-1".to_string(),
                name: "documents".to_string(),
                url_path: "/dav/documents".to_string(),
                fs_path: "/tank/documents".to_string(),
                dataset: Some("tank/documents".to_string()),
                read_only: false,
                enabled: true,
                allowed_users: vec!["admin".to_string()],
            }])
        }

        async fn token_status(&self) -> Result<HardwareTokenStatus> {
            Ok(HardwareTokenStatus {
                tpm2_present: true,
                tpm2_device: Some("/dev/tpm0".to_string()),
                tpm2_sealed: true,
                usb_tokens: vec![],
                active_vault_backend: VaultBackend::Tpm2Hardware,
                vault_unlocked: true,
                enrolled_volumes: vec![],
                boot_geli: BootGeliStatus {
                    provider: None,
                    algorithm: None,
                    key_length: None,
                    flags: vec![],
                    usb_boot_key_enrolled: false,
                    backup_metadata_path: None,
                    notes: String::new(),
                },
            })
        }

        async fn list_alerts(&self) -> Result<Vec<Alert>> {
            Ok(self.alerts.list().await)
        }

        async fn acknowledge_alert(&self, id: &str) -> Result<bool> {
            Ok(self.alerts.acknowledge(id).await)
        }

        async fn export_redacted_config(&self) -> Result<BackupBundle> {
            let mut cfg = ClusterConfig::default();
            cfg.rustfs.secret_key = "top-secret".to_string();
            BackupBundle::export_redacted(&cfg)
        }

        fn alert_engine(&self) -> AlertEngine {
            self.alerts.clone()
        }
    }

    pub async fn seed_alert(provider: &MockDataProvider) -> Alert {
        provider
            .alerts
            .emit(
                "POOL_CAPACITY_WARNING",
                AlertSeverity::Warning,
                "zpool:tank",
                "Pool tank at 85%",
                "Pool tank exceeded warning threshold.",
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{seed_alert, MockDataProvider};
    use super::*;

    #[tokio::test]
    async fn mcp_initialize_negotiates_protocol_version() {
        let server = McpServer::new(Arc::new(MockDataProvider::new()));

        let resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(1)),
                method: "initialize".to_string(),
                params: Some(json!({ "protocolVersion": "2025-03-26" })),
            })
            .await
            .unwrap();
        assert!(resp.error.is_none());
        let result = resp.result.unwrap();
        assert_eq!(result["protocolVersion"], "2025-03-26");
        assert_eq!(result["serverInfo"]["name"], "clusternas-mcp");
        assert_eq!(result["capabilities"]["resources"]["subscribe"], true);

        // Previous protocol version 2024-11-05 is also negotiated cleanly
        let resp_old = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(2)),
                method: "initialize".to_string(),
                params: Some(json!({ "protocolVersion": "2024-11-05" })),
            })
            .await
            .unwrap();
        assert_eq!(resp_old.result.unwrap()["protocolVersion"], "2024-11-05");

        // notifications/initialized with no id returns None
        let notif = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: None,
                method: "notifications/initialized".to_string(),
                params: None,
            })
            .await;
        assert!(notif.is_none());
    }

    #[tokio::test]
    async fn mcp_tools_list_returns_all_14_tools_with_schemas() {
        let server = McpServer::new(Arc::new(MockDataProvider::new()));
        let resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(10)),
                method: "tools/list".to_string(),
                params: None,
            })
            .await
            .unwrap();
        assert!(resp.error.is_none());
        let tools = resp.result.unwrap()["tools"].as_array().unwrap().clone();
        assert_eq!(tools.len(), 14);
        for tool in &tools {
            assert!(tool["name"].as_str().is_some());
            assert!(tool["description"].as_str().is_some());
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[tokio::test]
    async fn mcp_tools_call_executes_tools_and_validates_inputs() {
        let provider = Arc::new(MockDataProvider::new());
        let alert = seed_alert(&provider).await;
        let server = McpServer::new(provider);

        // Create dataset
        let resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(20)),
                method: "tools/call".to_string(),
                params: Some(json!({
                    "name": "create_zfs_dataset",
                    "arguments": {
                        "name": "tank/ai-models",
                        "compression": "zstd",
                        "encrypt_with_token": true
                    }
                })),
            })
            .await
            .unwrap();
        assert!(resp.error.is_none());
        let result = resp.result.unwrap();
        assert_eq!(result["isError"], false);
        let text = result["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["name"], "tank/ai-models");
        assert_eq!(parsed["encryption"], "aes-256-gcm");

        // Create S3 bucket
        let resp_s3 = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(21)),
                method: "tools/call".to_string(),
                params: Some(json!({
                    "name": "create_s3_bucket",
                    "arguments": { "name": "ml-artifacts" }
                })),
            })
            .await
            .unwrap();
        assert!(resp_s3.error.is_none());
        let s3_text = resp_s3.result.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(s3_text.contains("ml-artifacts"));

        // Acknowledge alert
        let resp_ack = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(22)),
                method: "tools/call".to_string(),
                params: Some(json!({
                    "name": "acknowledge_alert",
                    "arguments": { "id": alert.id }
                })),
            })
            .await
            .unwrap();
        let ack_text = resp_ack.result.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        let ack_json: Value = serde_json::from_str(&ack_text).unwrap();
        assert_eq!(ack_json["acknowledged"], true);

        // Export redacted config strips secrets
        let resp_cfg = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(23)),
                method: "tools/call".to_string(),
                params: Some(json!({
                    "name": "export_redacted_config",
                    "arguments": {}
                })),
            })
            .await
            .unwrap();
        let cfg_text = resp_cfg.result.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(cfg_text.contains("<REDACTED>"));
        assert!(!cfg_text.contains("top-secret"));

        // Unknown tool returns -32602
        let resp_unknown = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(24)),
                method: "tools/call".to_string(),
                params: Some(json!({ "name": "nonexistent_tool", "arguments": {} })),
            })
            .await
            .unwrap();
        assert_eq!(resp_unknown.error.unwrap().code, JSONRPC_INVALID_PARAMS);
    }

    #[tokio::test]
    async fn mcp_resources_list_read_and_subscribe() {
        let server = McpServer::new(Arc::new(MockDataProvider::new()));

        let list_resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(30)),
                method: "resources/list".to_string(),
                params: None,
            })
            .await
            .unwrap();
        let resources = list_resp.result.unwrap()["resources"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(resources.len(), 6);

        let read_resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(31)),
                method: "resources/read".to_string(),
                params: Some(json!({ "uri": RESOURCE_METRICS_SYSTEM })),
            })
            .await
            .unwrap();
        assert!(read_resp.error.is_none());
        let contents = &read_resp.result.unwrap()["contents"][0];
        assert_eq!(contents["uri"], RESOURCE_METRICS_SYSTEM);
        assert_eq!(contents["mimeType"], "application/json");
        assert!(contents["text"].as_str().unwrap().contains("nas-node-01"));

        // Unknown resource returns -32002
        let missing = server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(32)),
                method: "resources/read".to_string(),
                params: Some(json!({ "uri": "nas://unknown/resource" })),
            })
            .await
            .unwrap();
        assert_eq!(missing.error.unwrap().code, MCP_RESOURCE_NOT_FOUND);

        // Subscribe and unsubscribe tracking
        assert_eq!(server.active_subscribers().await, 0);
        server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(33)),
                method: "resources/subscribe".to_string(),
                params: Some(json!({ "uri": RESOURCE_ALERTS_ACTIVE })),
            })
            .await
            .unwrap();
        assert_eq!(server.active_subscribers().await, 1);
        assert_eq!(server.subscribed_uris().await, vec![RESOURCE_ALERTS_ACTIVE]);

        server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(json!(34)),
                method: "resources/unsubscribe".to_string(),
                params: Some(json!({ "uri": RESOURCE_ALERTS_ACTIVE })),
            })
            .await
            .unwrap();
        assert_eq!(server.active_subscribers().await, 0);
        assert!(server.subscribed_uris().await.is_empty());
    }
}
