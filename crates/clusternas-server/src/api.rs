use crate::agent::handle_agent_chat;
use crate::auth::{
    auth_and_rbac_middleware, authenticate_credentials, clear_session_cookie,
    ensure_at_least_one_admin, extract_cookie, list_freebsd_local_users, make_session_cookie,
    public_users, validate_username, AuthContext, PeerIp, SESSION_COOKIE_NAME,
};
use crate::state::{require_non_empty, AppState};
use axum::{
    extract::{Extension, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post, put},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chrono::Utc;
use clusternas_core::config::WebDavUser;
use clusternas_core::{
    validate_cidr, AgentChatRequest, AgentInfo, AuthSource, BackupBundle, BackupFormat,
    CreateDatasetRequest, CreatePoolRequest, UserAccount, UserRole, WebDavShare,
};
use clusternas_mcp::McpDataProvider;
use clusternas_webdav::hash_password;
use futures::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

pub type ApiResult<T> = Result<Json<T>, ApiError>;

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }
    pub fn internal(err: anyhow::Error) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("{err:#}"),
        }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(err: anyhow::Error) -> Self {
        Self::internal(err)
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(err: serde_json::Error) -> Self {
        Self::internal(anyhow::Error::from(err))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

pub fn api_router(state: Arc<AppState>) -> Router {
    Router::new()
        // Authentication & Session
        .route("/api/auth/status", get(auth_status))
        .route("/api/auth/setup", post(auth_setup))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/logout", post(auth_logout))
        // RBAC Account Management & IP Whitelists (Admin-only)
        .route("/api/access/config", get(get_access_config))
        .route("/api/access/settings", put(update_access_settings))
        .route("/api/access/users", post(create_access_user))
        .route(
            "/api/access/users/{username}",
            put(update_access_user).delete(delete_access_user),
        )
        .route("/api/access/sessions/revoke-all", post(revoke_all_sessions))
        // Telemetry & Disks
        .route("/api/telemetry", get(get_telemetry))
        .route("/api/disks", get(get_disks))
        .route("/api/disks/{device}/wipe", post(wipe_disk))
        .route("/api/disks/{device}/smart-test", post(smart_test_disk))
        // ZFS Pools, Datasets & Snapshots
        .route("/api/pools", get(get_pools).post(create_pool))
        .route("/api/pools/{name}", delete(delete_pool))
        .route("/api/pools/{name}/scrub", post(scrub_pool))
        .route("/api/datasets", post(create_dataset).delete(delete_dataset))
        .route(
            "/api/snapshots",
            get(get_snapshots).post(create_snapshot).delete(delete_snapshot),
        )
        .route("/api/snapshots/rollback", post(rollback_snapshot))
        // Protocols & RustFS S3
        .route("/api/protocols", get(get_protocols))
        .route("/api/protocols/disable-legacy", post(disable_legacy))
        .route("/api/protocols/rustfs/{action}", post(control_rustfs))
        .route("/api/s3/config", get(get_s3_config))
        .route("/api/s3/buckets", get(get_s3_buckets).post(create_s3_bucket))
        .route("/api/s3/buckets/{name}", delete(delete_s3_bucket))
        .route(
            "/api/s3/buckets/{name}/objects",
            get(list_s3_objects).post(upload_s3_object).delete(delete_s3_object),
        )
        .route("/api/s3/buckets/{name}/presign", post(presign_s3_object))
        // WebDAV & AFS
        .route("/api/webdav/shares", get(get_webdav).post(create_webdav_share))
        .route("/api/webdav/shares/{id}", delete(delete_webdav_share))
        .route("/api/webdav/users", post(create_webdav_user))
        .route("/api/afs", get(get_afs).put(update_afs))
        // Key Vault
        .route("/api/keyvault/status", get(get_keyvault_status))
        .route("/api/keyvault/enroll-tpm2", post(enroll_tpm2))
        .route("/api/keyvault/enroll-usb", post(enroll_usb))
        .route("/api/keyvault/unlock", post(unlock_volume))
        .route("/api/keyvault/lock", post(lock_volume))
        .route("/api/keyvault/boot-migration/plan", get(get_boot_migration_plan))
        .route("/api/keyvault/recovery-kit", post(export_recovery_kit))
        // Alerts
        .route("/api/alerts", get(get_alerts))
        .route("/api/alerts/{id}/ack", post(ack_alert))
        // Agent & MCP
        .route("/api/agent/info", get(get_agent_info))
        .route("/api/agent/select", post(select_agent))
        .route("/api/agent/chat", post(agent_chat))
        .route("/api/mcp/info", get(get_mcp_info))
        // Config Backup & Restore
        .route("/api/config/export", post(export_config))
        .route("/api/config/restore", post(restore_config))
        // Real-time SSE events
        .route("/api/events", get(events_sse))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth_and_rbac_middleware,
        ))
        .with_state(state)
}

async fn get_telemetry(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(s.sys.telemetry().await?)?))
}

async fn get_disks(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(s.sys.list_disks().await?)?))
}

async fn wipe_disk(
    State(s): State<Arc<AppState>>,
    Path(device): Path<String>,
) -> ApiResult<Value> {
    let msg = s.sys.wipe_disk(&device).await?;
    Ok(Json(json!({ "ok": true, "message": msg })))
}

#[derive(Deserialize)]
struct SmartTestReq {
    mode: String,
}

async fn smart_test_disk(
    State(s): State<Arc<AppState>>,
    Path(device): Path<String>,
    Json(req): Json<SmartTestReq>,
) -> ApiResult<Value> {
    let msg = s.sys.run_smart_test(&device, &req.mode).await?;
    Ok(Json(json!({ "ok": true, "message": msg })))
}

async fn get_pools(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(s.sys.list_pools().await?)?))
}

async fn create_pool(
    State(s): State<Arc<AppState>>,
    Json(req): Json<CreatePoolRequest>,
) -> ApiResult<Value> {
    let raw_key = if req.encrypt_with_token {
        let kv = s.keyvault.read().await;
        Some(kv.generate_and_store_volume_key(&req.name, "zpool")?)
    } else {
        None
    };
    let pool = s.sys.create_pool(&req, raw_key.as_deref()).await?;
    Ok(Json(serde_json::to_value(pool)?))
}

async fn delete_pool(
    State(s): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> ApiResult<Value> {
    s.sys.destroy_pool(&name).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn scrub_pool(
    State(s): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> ApiResult<Value> {
    s.sys.scrub_pool(&name).await?;
    Ok(Json(json!({ "ok": true, "message": format!("Scrub started on pool '{name}'") })))
}

async fn create_dataset(
    State(s): State<Arc<AppState>>,
    Json(req): Json<CreateDatasetRequest>,
) -> ApiResult<Value> {
    let ds = s.create_dataset(req).await?;
    Ok(Json(serde_json::to_value(ds)?))
}

#[derive(Deserialize)]
struct NameReq {
    name: String,
}

async fn delete_dataset(
    State(s): State<Arc<AppState>>,
    Json(req): Json<NameReq>,
) -> ApiResult<Value> {
    s.sys.destroy_dataset(&req.name).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_snapshots(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(s.sys.list_snapshots(None).await?)?))
}

#[derive(Deserialize)]
struct CreateSnapReq {
    dataset: String,
    snap_name: String,
}

async fn create_snapshot(
    State(s): State<Arc<AppState>>,
    Json(req): Json<CreateSnapReq>,
) -> ApiResult<Value> {
    let snap = s.sys.create_snapshot(&req.dataset, &req.snap_name).await?;
    Ok(Json(serde_json::to_value(snap)?))
}

#[derive(Deserialize)]
struct FullNameReq {
    full_name: String,
}

async fn rollback_snapshot(
    State(s): State<Arc<AppState>>,
    Json(req): Json<FullNameReq>,
) -> ApiResult<Value> {
    s.sys.rollback_snapshot(&req.full_name).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn delete_snapshot(
    State(s): State<Arc<AppState>>,
    Json(req): Json<FullNameReq>,
) -> ApiResult<Value> {
    s.sys.destroy_snapshot(&req.full_name).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_protocols(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let cfg = s.config.read().await.clone();
    Ok(Json(serde_json::to_value(s.sys.protocol_status(&cfg).await?)?))
}

async fn disable_legacy(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let actions = s.sys.disable_legacy_protocols().await?;
    Ok(Json(json!({ "actions": actions })))
}

async fn control_rustfs(
    State(s): State<Arc<AppState>>,
    Path(action): Path<String>,
) -> ApiResult<Value> {
    s.sync_rustfs_env().await?;
    let msg = s.sys.service_action("clusternas_rustfs", &action).await?;
    Ok(Json(json!({ "ok": true, "message": msg })))
}

async fn get_s3_config(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let cfg = s.config.read().await.clone();
    let protos = s.sys.protocol_status(&cfg).await?;
    let host = s
        .sys
        .telemetry()
        .await
        .map(|t| t.hostname)
        .unwrap_or_else(|_| cfg.node_name.clone());
    let scheme = if cfg.rustfs.tls_enabled { "https" } else { "http" };
    Ok(Json(json!({
        "endpoint": format!("{scheme}://{host}:{}", cfg.rustfs.s3_port),
        "console_url": format!("{scheme}://{host}:{}", cfg.rustfs.console_port),
        "access_key": cfg.rustfs.access_key,
        "data_dir": cfg.rustfs.data_dir,
        "running": protos.rustfs.running,
    })))
}

async fn get_s3_buckets(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let buckets = s.list_s3_buckets().await.unwrap_or_default();
    Ok(Json(serde_json::to_value(buckets)?))
}

async fn create_s3_bucket(
    State(s): State<Arc<AppState>>,
    Json(req): Json<NameReq>,
) -> ApiResult<Value> {
    s.create_s3_bucket(&req.name).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn delete_s3_bucket(
    State(s): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> ApiResult<Value> {
    s.s3_client().await.delete_bucket(&name).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn list_s3_objects(
    State(s): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> ApiResult<Value> {
    let objs = s.s3_client().await.list_objects(&name, None).await?;
    Ok(Json(serde_json::to_value(objs)?))
}

#[derive(Deserialize)]
struct UploadObjReq {
    key: String,
    content_b64: String,
    content_type: Option<String>,
}

async fn upload_s3_object(
    State(s): State<Arc<AppState>>,
    Path(name): Path<String>,
    Json(req): Json<UploadObjReq>,
) -> ApiResult<Value> {
    let data = B64
        .decode(&req.content_b64)
        .map_err(|e| ApiError::bad_request(format!("Invalid base64 payload: {e}")))?;
    s.s3_client()
        .await
        .put_object(&name, &req.key, data, req.content_type.as_deref())
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct KeyReq {
    key: String,
}

async fn delete_s3_object(
    State(s): State<Arc<AppState>>,
    Path(name): Path<String>,
    Json(req): Json<KeyReq>,
) -> ApiResult<Value> {
    s.s3_client().await.delete_object(&name, &req.key).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct PresignReq {
    key: String,
    expires_secs: Option<u64>,
}

async fn presign_s3_object(
    State(s): State<Arc<AppState>>,
    Path(name): Path<String>,
    Json(req): Json<PresignReq>,
) -> ApiResult<Value> {
    let url = s
        .s3_client()
        .await
        .presign_get_url(&name, &req.key, req.expires_secs.unwrap_or(3600))?;
    Ok(Json(json!({ "url": url })))
}

async fn get_webdav(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let cfg = s.config.read().await;
    let users: Vec<Value> = cfg
        .webdav
        .users
        .iter()
        .map(|u| json!({ "username": u.username, "read_only": u.read_only }))
        .collect();
    Ok(Json(json!({
        "port": cfg.webdav.port,
        "enabled": cfg.webdav.enabled,
        "shares": cfg.webdav.shares,
        "users": users,
    })))
}

#[derive(Deserialize)]
struct CreateWebDavShareReq {
    name: String,
    url_path: String,
    fs_path: String,
    dataset: Option<String>,
    read_only: bool,
}

async fn create_webdav_share(
    State(s): State<Arc<AppState>>,
    Json(req): Json<CreateWebDavShareReq>,
) -> ApiResult<Value> {
    let name = require_non_empty(&req.name, "name")?;
    let fs_path = require_non_empty(&req.fs_path, "fs_path")?;
    let clean_url = format!("/{}", req.url_path.trim().trim_matches('/'));
    if !std::path::Path::new(&fs_path).exists() {
        let _ = std::fs::create_dir_all(&fs_path);
    }
    let share = WebDavShare {
        id: Uuid::new_v4().to_string(),
        name,
        url_path: clean_url,
        fs_path,
        dataset: req.dataset,
        read_only: req.read_only,
        enabled: true,
        allowed_users: vec![],
    };
    {
        let mut cfg = s.config.write().await;
        cfg.webdav.shares.retain(|x| x.url_path != share.url_path);
        cfg.webdav.shares.push(share.clone());
    }
    s.save_config().await?;
    Ok(Json(serde_json::to_value(share)?))
}

async fn delete_webdav_share(
    State(s): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    {
        let mut cfg = s.config.write().await;
        cfg.webdav.shares.retain(|x| x.id != id);
    }
    s.save_config().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CreateWebDavUserReq {
    username: String,
    password: String,
    read_only: bool,
}

async fn create_webdav_user(
    State(s): State<Arc<AppState>>,
    Json(req): Json<CreateWebDavUserReq>,
) -> ApiResult<Value> {
    let username = require_non_empty(&req.username, "username")?;
    if req.password.len() < 6 {
        return Err(ApiError::bad_request(
            "WebDAV password must be at least 6 characters",
        ));
    }
    let password_hash = hash_password(&req.password)?;
    {
        let mut cfg = s.config.write().await;
        cfg.webdav.users.retain(|u| u.username != username);
        cfg.webdav.users.push(WebDavUser {
            username,
            password_hash,
            read_only: req.read_only,
        });
    }
    s.save_config().await?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_afs(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let cfg = s.config.read().await.clone();
    let protos = s.sys.protocol_status(&cfg).await?;
    Ok(Json(json!({
        "enabled": cfg.afs.enabled,
        "cell_name": cfg.afs.cell_name,
        "data_path": cfg.afs.data_path,
        "notes": cfg.afs.notes,
        "installed": protos.afs.installed,
        "running": protos.afs.running,
    })))
}

#[derive(Deserialize)]
struct UpdateAfsReq {
    enabled: bool,
    cell_name: String,
    data_path: String,
}

async fn update_afs(
    State(s): State<Arc<AppState>>,
    Json(req): Json<UpdateAfsReq>,
) -> ApiResult<Value> {
    {
        let mut cfg = s.config.write().await;
        cfg.afs.enabled = req.enabled;
        cfg.afs.cell_name = req.cell_name;
        cfg.afs.data_path = PathBuf::from(req.data_path);
    }
    s.save_config().await?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_keyvault_status(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(s.hardware_token_status().await?)?))
}

async fn enroll_tpm2(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let receipt = {
        let kv = s.keyvault.read().await;
        kv.enroll_tpm2()?
    };
    {
        let mut cfg = s.config.write().await;
        cfg.keyvault.backend = receipt.backend;
    }
    s.save_config().await?;
    Ok(Json(json!({
        "ok": true,
        "recovery_key_hex": receipt.recovery_key_hex,
        "message": receipt.notes,
    })))
}

#[derive(Deserialize)]
struct EnrollUsbReq {
    block_device: String,
    recovery_passphrase: String,
    combine_with_tpm2: bool,
}

async fn enroll_usb(
    State(s): State<Arc<AppState>>,
    Json(req): Json<EnrollUsbReq>,
) -> ApiResult<Value> {
    let receipt = {
        let kv = s.keyvault.read().await;
        kv.enroll_usb_token(
            &req.block_device,
            &req.recovery_passphrase,
            req.combine_with_tpm2,
        )?
    };
    {
        let mut cfg = s.config.write().await;
        cfg.keyvault.backend = receipt.backend;
    }
    s.save_config().await?;
    Ok(Json(json!({
        "ok": true,
        "recovery_key_hex": receipt.recovery_key_hex,
        "message": receipt.notes,
    })))
}

#[derive(Deserialize)]
struct TargetReq {
    target: String,
}

async fn unlock_volume(
    State(s): State<Arc<AppState>>,
    Json(req): Json<TargetReq>,
) -> ApiResult<Value> {
    let raw_key = {
        let kv = s.keyvault.read().await;
        kv.retrieve_volume_key(&req.target)?
    };
    s.sys.load_zfs_key(&req.target, &raw_key).await?;
    Ok(Json(json!({
        "ok": true,
        "message": format!("Unlocked and mounted '{}'", req.target)
    })))
}

async fn lock_volume(
    State(s): State<Arc<AppState>>,
    Json(req): Json<TargetReq>,
) -> ApiResult<Value> {
    s.sys.unload_zfs_key(&req.target).await?;
    Ok(Json(json!({
        "ok": true,
        "message": format!("Unmounted and unloaded encryption key for '{}'", req.target)
    })))
}

async fn get_boot_migration_plan(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let usb = s.sys.list_usb_devices().await.unwrap_or_default();
    let geli = s.sys.boot_geli_status().await?;
    let plan = {
        let kv = s.keyvault.read().await;
        kv.plan_boot_geli_migration(&geli, &usb, true)
    };
    Ok(Json(serde_json::to_value(plan)?))
}

#[derive(Deserialize)]
struct PassphraseReq {
    passphrase: String,
}

async fn export_recovery_kit(
    State(s): State<Arc<AppState>>,
    Json(req): Json<PassphraseReq>,
) -> ApiResult<Value> {
    let kit_json = {
        let kv = s.keyvault.read().await;
        kv.export_recovery_kit(&req.passphrase)?
    };
    let node = s.config.read().await.node_name.clone();
    Ok(Json(json!({
        "filename": format!("{node}-recovery-kit.json"),
        "kit_json": kit_json,
    })))
}

async fn get_alerts(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(s.alerts.list().await)?))
}

async fn ack_alert(
    State(s): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let ok = s.alerts.acknowledge(&id).await;
    Ok(Json(json!({ "ok": ok })))
}

async fn get_agent_info(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let cfg = s.config.read().await.clone();
    let installed = s.sys.detect_agents().await.unwrap_or_default();
    let host = s
        .sys
        .telemetry()
        .await
        .map(|t| t.hostname)
        .unwrap_or_else(|_| cfg.node_name.clone());
    let subs = s.alerts.subscriber_count();
    let info = AgentInfo {
        selected_agent: cfg.agent.preferred_agent,
        installed_agents: installed,
        mcp_endpoint: format!("https://{host}:{}/mcp", cfg.server.https_port),
        mcp_stdio_bin: "/usr/local/bin/clusternas-mcp".into(),
        active_subscribers: subs,
    };
    Ok(Json(serde_json::to_value(info)?))
}

#[derive(Deserialize)]
struct SelectAgentReq {
    agent: String,
}

async fn select_agent(
    State(s): State<Arc<AppState>>,
    Json(req): Json<SelectAgentReq>,
) -> ApiResult<Value> {
    {
        let mut cfg = s.config.write().await;
        cfg.agent.preferred_agent = req.agent;
    }
    s.save_config().await?;
    Ok(Json(json!({ "ok": true })))
}

async fn agent_chat(
    State(s): State<Arc<AppState>>,
    ctx: Option<Extension<AuthContext>>,
    Json(req): Json<AgentChatRequest>,
) -> ApiResult<Value> {
    let role = ctx.map(|Extension(c)| c.role).unwrap_or(UserRole::Admin);
    let resp = handle_agent_chat(&s, req, role).await?;
    Ok(Json(serde_json::to_value(resp)?))
}

async fn get_mcp_info(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let cfg = s.config.read().await.clone();
    let host = s
        .sys
        .telemetry()
        .await
        .map(|t| t.hostname)
        .unwrap_or_else(|_| cfg.node_name.clone());
    let mcp_opt = s.mcp_server.read().await.clone();
    if let Some(mcp) = mcp_opt {
        let info = mcp.info().await;
        Ok(Json(json!({
            "endpoint": format!("https://{host}:{}/mcp", cfg.server.https_port),
            "stdio_bin": "/usr/local/bin/clusternas-mcp",
            "tools": info.tools,
            "resources": info.resources,
            "active_subscribers": info.active_subscribers,
        })))
    } else {
        Ok(Json(json!({
            "endpoint": format!("https://{host}:{}/mcp", cfg.server.https_port),
            "stdio_bin": "/usr/local/bin/clusternas-mcp",
            "tools": [],
            "resources": [],
            "active_subscribers": 0,
        })))
    }
}

#[derive(Deserialize)]
struct ExportConfigReq {
    format: BackupFormat,
    passphrase: Option<String>,
}

async fn export_config(
    State(s): State<Arc<AppState>>,
    Json(req): Json<ExportConfigReq>,
) -> ApiResult<Value> {
    let cfg = s.config.read().await;
    let bundle = match req.format {
        BackupFormat::RedactedJson => BackupBundle::export_redacted(&cfg)?,
        BackupFormat::EncryptedFull => {
            let pass = req
                .passphrase
                .as_deref()
                .ok_or_else(|| ApiError::bad_request("Passphrase required for encrypted export"))?;
            BackupBundle::export_encrypted(&cfg, pass)?
        }
    };
    Ok(Json(serde_json::to_value(bundle)?))
}

#[derive(Deserialize)]
struct RestoreConfigReq {
    bundle: BackupBundle,
    passphrase: Option<String>,
    dry_run: bool,
}

#[derive(Serialize)]
struct RestoreConfigResp {
    ok: bool,
    diff_summary: Vec<String>,
    applied: bool,
}

async fn restore_config(
    State(s): State<Arc<AppState>>,
    Json(req): Json<RestoreConfigReq>,
) -> ApiResult<RestoreConfigResp> {
    let incoming = req.bundle.restore(req.passphrase.as_deref())?;
    let current = s.config.read().await.clone();
    let mut diffs = Vec::new();
    if current.node_name != incoming.node_name {
        diffs.push(format!("node_name: {} -> {}", current.node_name, incoming.node_name));
    }
    if current.rustfs.s3_port != incoming.rustfs.s3_port
        || current.rustfs.data_dir != incoming.rustfs.data_dir
    {
        diffs.push(format!(
            "rustfs: port {} ({}) -> port {} ({})",
            current.rustfs.s3_port,
            current.rustfs.data_dir.display(),
            incoming.rustfs.s3_port,
            incoming.rustfs.data_dir.display()
        ));
    }
    if current.webdav.shares.len() != incoming.webdav.shares.len() {
        diffs.push(format!(
            "webdav.shares: {} -> {}",
            current.webdav.shares.len(),
            incoming.webdav.shares.len()
        ));
    }
    if current.afs.enabled != incoming.afs.enabled || current.afs.cell_name != incoming.afs.cell_name {
        diffs.push(format!(
            "afs: enabled={} ({}) -> enabled={} ({})",
            current.afs.enabled, current.afs.cell_name, incoming.afs.enabled, incoming.afs.cell_name
        ));
    }
    if current.agent.preferred_agent != incoming.agent.preferred_agent {
        diffs.push(format!(
            "agent.preferred_agent: {} -> {}",
            current.agent.preferred_agent, incoming.agent.preferred_agent
        ));
    }

    if !req.dry_run {
        // Preserve live secrets if restoring a redacted bundle
        let mut merged = incoming;
        if merged.rustfs.secret_key == "<REDACTED>" || merged.rustfs.secret_key.is_empty() {
            merged.rustfs.secret_key = current.rustfs.secret_key;
        }
        if merged.server.api_token_hash.as_deref() == Some("<REDACTED>") {
            merged.server.api_token_hash = current.server.api_token_hash;
        }
        if merged.webdav.users.iter().any(|u| u.password_hash == "<REDACTED>") {
            merged.webdav.users = current.webdav.users;
        }
        if merged.access.users.iter().any(|u| u.password_hash == "<REDACTED>") {
            merged.access.users = current.access.users;
        }
        *s.config.write().await = merged;
        s.save_config().await?;
    }

    Ok(Json(RestoreConfigResp {
        ok: true,
        diff_summary: diffs,
        applied: !req.dry_run,
    }))
}

async fn events_sse(
    State(s): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let alert_rx = s.alerts.subscribe();
    let tel_rx = s.telemetry_tx.subscribe();

    let stream = stream::unfold((alert_rx, tel_rx), |(mut a_rx, mut t_rx)| async move {
        loop {
            tokio::select! {
                Ok(alert) = a_rx.recv() => {
                    if let Ok(json) = serde_json::to_string(&alert) {
                        return Some((Ok(Event::default().event("alert").data(json)), (a_rx, t_rx)));
                    }
                }
                Ok(tel) = t_rx.recv() => {
                    if let Ok(json) = serde_json::to_string(&tel) {
                        return Some((Ok(Event::default().event("telemetry").data(json)), (a_rx, t_rx)));
                    }
                }
                else => return None,
            }
        }
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

// ---------------------------------------------------------------------------
// Authentication, RBAC User Management & IP Whitelist Endpoints
// ---------------------------------------------------------------------------

async fn auth_status(
    State(s): State<Arc<AppState>>,
    peer: Option<Extension<PeerIp>>,
    ctx: Option<Extension<AuthContext>>,
) -> ApiResult<Value> {
    let cfg = s.config.read().await;
    let client_ip = peer
        .map(|Extension(PeerIp(ip))| ip)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        .to_string();
    let needs_setup = cfg.access.users.is_empty() && !cfg.access.allow_bsd_system_auth;
    let user = ctx.map(|Extension(c)| {
        json!({
            "username": c.username,
            "role": c.role,
            "source": c.source,
            "client_ip": c.client_ip.to_string(),
        })
    });
    Ok(Json(json!({
        "auth_enabled": cfg.access.auth_enabled,
        "needs_setup": needs_setup,
        "has_local_users": !cfg.access.users.is_empty(),
        "allow_bsd_system_auth": cfg.access.allow_bsd_system_auth,
        "bsd_wheel_is_admin": cfg.access.bsd_wheel_is_admin,
        "authenticated": !cfg.access.auth_enabled || user.is_some(),
        "user": user,
        "client_ip": client_ip,
    })))
}

#[derive(Deserialize)]
struct AuthSetupReq {
    username: String,
    password: String,
}

async fn auth_setup(
    State(s): State<Arc<AppState>>,
    peer: Option<Extension<PeerIp>>,
    Json(req): Json<AuthSetupReq>,
) -> Result<Response, ApiError> {
    let username = validate_username(&req.username).map_err(|e| ApiError::bad_request(e.to_string()))?;
    if req.password.len() < 8 {
        return Err(ApiError::bad_request(
            "Admin password must be at least 8 characters",
        ));
    }
    let ttl_hours = {
        let mut cfg = s.config.write().await;
        if !cfg.access.users.is_empty() {
            return Err(ApiError::bad_request(
                "Initial admin setup already completed; sign in instead",
            ));
        }
        let password_hash = hash_password(&req.password)?;
        cfg.access.users.push(UserAccount {
            username: username.clone(),
            role: UserRole::Admin,
            source: AuthSource::LocalVault,
            password_hash,
            enabled: true,
            created_at: Utc::now(),
            last_login: Some(Utc::now()),
        });
        cfg.access.session_ttl_hours
    };
    s.save_config().await?;

    let ip = peer
        .map(|Extension(PeerIp(ip))| ip)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let (token, sess) = s
        .sessions
        .create(username, UserRole::Admin, AuthSource::LocalVault, ip, ttl_hours)
        .await;
    let mut resp = Json(json!({ "ok": true, "session": sess, "token": token })).into_response();
    let cookie = make_session_cookie(&token, ttl_hours, false);
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    Ok(resp)
}

#[derive(Deserialize)]
struct AuthLoginReq {
    username: String,
    password: String,
}

async fn auth_login(
    State(s): State<Arc<AppState>>,
    peer: Option<Extension<PeerIp>>,
    Json(req): Json<AuthLoginReq>,
) -> Result<Response, ApiError> {
    let (role, source) = authenticate_credentials(&s, &req.username, &req.password)
        .await
        .map_err(|e| ApiError {
            status: StatusCode::UNAUTHORIZED,
            message: e.to_string(),
        })?;

    let ttl_hours = {
        let mut cfg = s.config.write().await;
        if let Some(u) = cfg.access.users.iter_mut().find(|u| u.username == req.username.trim()) {
            u.last_login = Some(Utc::now());
        }
        cfg.access.session_ttl_hours
    };
    let _ = s.save_config().await;

    let ip = peer
        .map(|Extension(PeerIp(ip))| ip)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let (token, sess) = s
        .sessions
        .create(req.username.trim().to_string(), role, source, ip, ttl_hours)
        .await;

    let mut resp = Json(json!({
        "ok": true,
        "session": sess,
        "token": token,
    }))
    .into_response();
    let cookie = make_session_cookie(&token, ttl_hours, false);
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    Ok(resp)
}

async fn auth_logout(
    State(s): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if let Some(tok) = extract_cookie(&headers, SESSION_COOKIE_NAME) {
        s.sessions.remove(&tok).await;
    }
    let mut resp = Json(json!({ "ok": true })).into_response();
    if let Ok(val) = HeaderValue::from_str(&clear_session_cookie()) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    Ok(resp)
}

async fn get_access_config(
    State(s): State<Arc<AppState>>,
    peer: Option<Extension<PeerIp>>,
) -> ApiResult<Value> {
    let cfg = s.config.read().await;
    let sessions = s.sessions.list_active().await;
    let bsd_users = list_freebsd_local_users();
    let client_ip = peer
        .map(|Extension(PeerIp(ip))| ip)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        .to_string();
    Ok(Json(json!({
        "auth_enabled": cfg.access.auth_enabled,
        "allow_bsd_system_auth": cfg.access.allow_bsd_system_auth,
        "bsd_wheel_is_admin": cfg.access.bsd_wheel_is_admin,
        "session_ttl_hours": cfg.access.session_ttl_hours,
        "mcp_ip_whitelist_enabled": cfg.access.mcp_ip_whitelist_enabled,
        "mcp_require_token": cfg.access.mcp_require_token,
        "mcp_allowed_cidrs": cfg.access.mcp_allowed_cidrs,
        "web_ip_whitelist_enabled": cfg.access.web_ip_whitelist_enabled,
        "web_allowed_cidrs": cfg.access.web_allowed_cidrs,
        "users": public_users(&cfg.access.users),
        "active_sessions": sessions,
        "local_bsd_users": bsd_users,
        "client_ip": client_ip,
    })))
}

#[derive(Deserialize)]
struct UpdateAccessSettingsReq {
    auth_enabled: bool,
    allow_bsd_system_auth: bool,
    bsd_wheel_is_admin: bool,
    session_ttl_hours: u64,
    mcp_ip_whitelist_enabled: bool,
    mcp_require_token: bool,
    mcp_allowed_cidrs: Vec<String>,
    web_ip_whitelist_enabled: bool,
    web_allowed_cidrs: Vec<String>,
}

async fn update_access_settings(
    State(s): State<Arc<AppState>>,
    Json(req): Json<UpdateAccessSettingsReq>,
) -> ApiResult<Value> {
    let mut validated_mcp = Vec::new();
    for c in &req.mcp_allowed_cidrs {
        if !c.trim().is_empty() {
            validated_mcp.push(
                validate_cidr(c).map_err(|e| ApiError::bad_request(e.to_string()))?,
            );
        }
    }
    let mut validated_web = Vec::new();
    for c in &req.web_allowed_cidrs {
        if !c.trim().is_empty() {
            validated_web.push(
                validate_cidr(c).map_err(|e| ApiError::bad_request(e.to_string()))?,
            );
        }
    }

    {
        let mut cfg = s.config.write().await;
        if req.auth_enabled {
            ensure_at_least_one_admin(
                &cfg.access.users,
                req.allow_bsd_system_auth && req.bsd_wheel_is_admin,
            )
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        }
        cfg.access.auth_enabled = req.auth_enabled;
        cfg.access.allow_bsd_system_auth = req.allow_bsd_system_auth;
        cfg.access.bsd_wheel_is_admin = req.bsd_wheel_is_admin;
        cfg.access.session_ttl_hours = req.session_ttl_hours.clamp(1, 720);
        cfg.access.mcp_ip_whitelist_enabled = req.mcp_ip_whitelist_enabled;
        cfg.access.mcp_require_token = req.mcp_require_token;
        cfg.access.mcp_allowed_cidrs = validated_mcp;
        cfg.access.web_ip_whitelist_enabled = req.web_ip_whitelist_enabled;
        cfg.access.web_allowed_cidrs = validated_web;
    }
    s.save_config().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CreateAccessUserReq {
    username: String,
    role: UserRole,
    source: AuthSource,
    password: Option<String>,
    enabled: Option<bool>,
}

async fn create_access_user(
    State(s): State<Arc<AppState>>,
    Json(req): Json<CreateAccessUserReq>,
) -> ApiResult<Value> {
    let username =
        validate_username(&req.username).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let password_hash = match req.source {
        AuthSource::LocalVault => {
            let pw = req.password.as_deref().unwrap_or("");
            if pw.len() < 8 {
                return Err(ApiError::bad_request(
                    "Password must be at least 8 characters for Local Vault accounts",
                ));
            }
            hash_password(pw)?
        }
        AuthSource::SystemBsd => String::new(),
    };

    let acct = UserAccount {
        username: username.clone(),
        role: req.role,
        source: req.source,
        password_hash,
        enabled: req.enabled.unwrap_or(true),
        created_at: Utc::now(),
        last_login: None,
    };

    {
        let mut cfg = s.config.write().await;
        if cfg.access.users.iter().any(|u| u.username == username) {
            return Err(ApiError::bad_request(format!(
                "Account '{username}' already exists"
            )));
        }
        cfg.access.users.push(acct.clone());
    }
    s.save_config().await?;
    Ok(Json(serde_json::to_value(
        clusternas_core::PublicUserAccount::from(&acct),
    )?))
}

#[derive(Deserialize)]
struct UpdateAccessUserReq {
    role: Option<UserRole>,
    enabled: Option<bool>,
    password: Option<String>,
}

async fn update_access_user(
    State(s): State<Arc<AppState>>,
    Path(username): Path<String>,
    Json(req): Json<UpdateAccessUserReq>,
) -> ApiResult<Value> {
    let updated = {
        let mut cfg = s.config.write().await;
        let allow_wheel = cfg.access.allow_bsd_system_auth && cfg.access.bsd_wheel_is_admin;
        let mut clone_users = cfg.access.users.clone();
        let Some(target) = clone_users.iter_mut().find(|u| u.username == username) else {
            return Err(ApiError::bad_request(format!(
                "Account '{username}' not found"
            )));
        };
        if let Some(role) = req.role {
            target.role = role;
        }
        if let Some(enabled) = req.enabled {
            target.enabled = enabled;
        }
        if let Some(pw) = req.password.as_deref() {
            if !pw.is_empty() {
                if target.source != AuthSource::LocalVault {
                    return Err(ApiError::bad_request(
                        "Cannot set ClusterNAS password on a FreeBSD local system account (change it with `passwd` on the host)",
                    ));
                }
                if pw.len() < 8 {
                    return Err(ApiError::bad_request(
                        "New password must be at least 8 characters",
                    ));
                }
                target.password_hash = hash_password(pw)?;
            }
        }
        let out = clusternas_core::PublicUserAccount::from(&*target);
        ensure_at_least_one_admin(&clone_users, allow_wheel)
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        cfg.access.users = clone_users;
        out
    };
    s.save_config().await?;
    Ok(Json(serde_json::to_value(updated)?))
}

async fn delete_access_user(
    State(s): State<Arc<AppState>>,
    Path(username): Path<String>,
    ctx: Option<Extension<AuthContext>>,
) -> ApiResult<Value> {
    if let Some(Extension(c)) = ctx {
        if c.username == username {
            return Err(ApiError::bad_request(
                "Cannot delete your own active account while signed in",
            ));
        }
    }
    {
        let mut cfg = s.config.write().await;
        let allow_wheel = cfg.access.allow_bsd_system_auth && cfg.access.bsd_wheel_is_admin;
        let mut next_users = cfg.access.users.clone();
        let before = next_users.len();
        next_users.retain(|u| u.username != username);
        if next_users.len() == before {
            return Err(ApiError::bad_request(format!(
                "Account '{username}' not found"
            )));
        }
        ensure_at_least_one_admin(&next_users, allow_wheel)
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        cfg.access.users = next_users;
    }
    s.save_config().await?;
    Ok(Json(json!({ "ok": true })))
}

async fn revoke_all_sessions(
    State(s): State<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    let keep = extract_cookie(&headers, SESSION_COOKIE_NAME);
    let revoked = s.sessions.revoke_all_except(keep.as_deref()).await;
    Ok(Json(json!({ "ok": true, "revoked": revoked })))
}
