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

#[derive(Debug)]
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
        // Entropy Wall (urandom.ssh + urandom.ai) & Post-Quantum OpenSSH
        .route("/api/entropy/status", get(get_entropy_status))
        .route("/api/entropy/passphrase", post(generate_entropy_passphrase))
        .route("/api/entropy/reseed-kernel", post(reseed_kernel_entropy))
        .route("/api/entropy/harden-ssh", post(harden_ssh_pq))
        // App Store (Packaged One-Click Apps)
        .route("/api/apps", get(crate::apps::list_apps))
        .route("/api/apps/{id}/install", post(crate::apps::install_app))
        .route("/api/apps/{id}/control", post(crate::apps::control_app))
        .route("/api/apps/{id}/uninstall", post(crate::apps::uninstall_app))
        .route("/api/apps/{id}/logs", get(crate::apps::get_app_logs))
        // Git Forge (Enroute S3 Git Server Management UI)
        .route("/api/forge/status", get(crate::forge::get_forge_status))
        .route(
            "/api/forge/repos",
            get(crate::forge::list_forge_repos).post(crate::forge::create_forge_repo),
        )
        .route("/api/forge/repo", delete(crate::forge::delete_forge_repo))
        .route(
            "/api/forge/repo/overview",
            get(crate::forge::get_repo_overview),
        )
        .route("/api/forge/repo/blob", get(crate::forge::get_repo_blob))
        .route(
            "/api/forge/repo/commit",
            post(crate::forge::commit_repo_file),
        )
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

// ---------- Entropy Wall (urandom.ssh + urandom.ai) & Post-Quantum OpenSSH ----------

const SSH_PQ_DROPIN_DIR: &str = "/etc/ssh/sshd_config.d";
const SSH_PQ_DROPIN_PATH: &str = "/etc/ssh/sshd_config.d/90-clusternas-pq.conf";
const SSHD_CONFIG_PATH: &str = "/etc/ssh/sshd_config";

fn has_tpm2_getrandom() -> bool {
    std::path::Path::new("/dev/tpm0").exists()
        && std::path::Path::new("/usr/local/bin/tpm2_getrandom").exists()
}

fn urandom_devd_bin() -> Option<String> {
    for candidate in ["/usr/local/bin/urandom-devd", "/usr/bin/urandom-devd"] {
        if std::path::Path::new(candidate).exists() {
            return Some(candidate.to_string());
        }
    }
    None
}

async fn probe_urandom_server_healthz(addr: &str) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let fut = async {
        let mut stream = tokio::net::TcpStream::connect(addr).await.ok()?;
        stream
            .write_all(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await
            .ok()?;
        let mut resp = Vec::with_capacity(256);
        let _ = stream.read_to_end(&mut resp).await;
        let text = String::from_utf8_lossy(&resp);
        Some(text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200"))
    };
    tokio::time::timeout(Duration::from_millis(600), fut)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

#[derive(Debug, Clone, Serialize)]
struct SshPqStatus {
    hardening_profile_installed: bool,
    kex_algorithms: Vec<String>,
    ciphers: Vec<String>,
    macs: Vec<String>,
    rekey_limit: String,
    pq_kex_preferred: bool,
    legacy_nist_curves_removed: bool,
    rekey_limit_enforced: bool,
}

async fn inspect_sshd_posture() -> SshPqStatus {
    let profile_installed = std::path::Path::new(SSH_PQ_DROPIN_PATH).exists();
    let mut kex_algorithms = Vec::new();
    let mut ciphers = Vec::new();
    let mut macs = Vec::new();
    let mut rekey_limit = String::from("unknown");

    if let Ok(Ok(out)) = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::process::Command::new("sshd").arg("-T").output(),
    )
    .await
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                let mut parts = line.splitn(2, char::is_whitespace);
                let Some(key) = parts.next() else { continue };
                let Some(val) = parts.next().map(str::trim) else {
                    continue;
                };
                match key.to_ascii_lowercase().as_str() {
                    "kexalgorithms" => {
                        kex_algorithms = val
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                    "ciphers" => {
                        ciphers = val
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                    "macs" => {
                        macs = val
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                    "rekeylimit" => {
                        rekey_limit = val.to_string();
                    }
                    _ => {}
                }
            }
        }
    }

    let pq_kex_preferred = kex_algorithms
        .first()
        .map(|k| k.contains("mlkem768") || k.contains("sntrup761"))
        .unwrap_or(false);
    let legacy_nist_curves_removed = !kex_algorithms.is_empty()
        && !kex_algorithms.iter().any(|k| k.contains("nistp"));
    let rekey_limit_enforced =
        !rekey_limit.is_empty() && rekey_limit != "0 0" && rekey_limit != "unknown";

    SshPqStatus {
        hardening_profile_installed: profile_installed,
        kex_algorithms,
        ciphers,
        macs,
        rekey_limit,
        pq_kex_preferred,
        legacy_nist_curves_removed,
        rekey_limit_enforced,
    }
}

async fn get_entropy_status() -> ApiResult<Value> {
    let devd_bin = urandom_devd_bin();
    let urandom_cli_installed = std::path::Path::new("/usr/local/bin/urandom").exists();
    let socket_path = std::env::var("URANDOM_AI_SOCKET")
        .unwrap_or_else(|_| clusternas_keyvault::crypto::URANDOM_SOCKET_PATH.to_string());
    let socket_present = std::path::Path::new(&socket_path).exists();
    let socket_path_clone = socket_path.clone();
    let socket_streaming = tokio::task::spawn_blocking(move || {
        clusternas_keyvault::crypto::read_urandom_socket_bytes(&socket_path_clone, 16).is_some()
    })
    .await
    .unwrap_or(false);

    // Run `urandom-devd health --json` (mixing TPM 2.0 when available)
    let mut health_json: Option<Value> = None;
    let mut health_error: Option<String> = None;
    if let Some(bin) = &devd_bin {
        let mut cmd = tokio::process::Command::new(bin);
        cmd.args(["health", "--json"]);
        if has_tpm2_getrandom() {
            cmd.args(["--mix-cmd", "/usr/local/bin/tpm2_getrandom 32"]);
        }
        match tokio::time::timeout(Duration::from_secs(12), cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => {
                match serde_json::from_slice::<Value>(&out.stdout) {
                    Ok(v) => health_json = Some(v),
                    Err(e) => health_error = Some(format!("Invalid JSON from urandom-devd: {e}")),
                }
            }
            Ok(Ok(out)) => {
                health_error = Some(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            Ok(Err(e)) => health_error = Some(format!("Failed to execute urandom-devd: {e}")),
            Err(_) => health_error = Some("urandom-devd health check timed out".to_string()),
        }
    }

    // FreeBSD kernel random sources (`sysctl -n kern.random.random_sources`)
    let kernel_random_sources = match tokio::time::timeout(
        Duration::from_secs(3),
        tokio::process::Command::new("sysctl")
            .args(["-n", "kern.random.random_sources"])
            .output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
        _ => String::new(),
    };

    let urandom_server_running = probe_urandom_server_healthz("127.0.0.1:8787").await;
    let ssh_pq = inspect_sshd_posture().await;

    let samples = health_json
        .as_ref()
        .and_then(|v| v.get("samples"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let rct_passed = health_json
        .as_ref()
        .and_then(|v| v.get("rct_passed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let apt_passed = health_json
        .as_ref()
        .and_then(|v| v.get("apt_passed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ones_fraction = health_json
        .as_ref()
        .and_then(|v| v.get("ones_fraction"))
        .and_then(Value::as_f64);
    let sources: Vec<String> = health_json
        .as_ref()
        .and_then(|v| v.get("sources"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    Ok(Json(json!({
        "urandom_devd_installed": devd_bin.is_some(),
        "urandom_cli_installed": urandom_cli_installed,
        "socket_path": socket_path,
        "socket_present": socket_present,
        "socket_streaming": socket_streaming,
        "keyvault_mixing_active": socket_streaming,
        "tpm2_entropy_mixing": has_tpm2_getrandom(),
        "urandom_server_running": urandom_server_running,
        "urandom_server_url": "http://127.0.0.1:8787",
        "kernel_random_sources": kernel_random_sources,
        "health": {
            "samples": samples,
            "rct_passed": rct_passed,
            "apt_passed": apt_passed,
            "ones_fraction": ones_fraction,
            "sources": sources,
            "error": health_error,
        },
        "ssh_pq": ssh_pq,
        "checked_at": Utc::now(),
    })))
}

#[derive(Deserialize)]
struct EntropyPassphraseReq {
    words: Option<u32>,
}

async fn generate_entropy_passphrase(Json(req): Json<EntropyPassphraseReq>) -> ApiResult<Value> {
    let bin = urandom_devd_bin().ok_or_else(|| {
        ApiError::bad_request("urandom-devd is not installed on this NAS host")
    })?;
    let words = req.words.unwrap_or(6).clamp(4, 12);
    let mut cmd = tokio::process::Command::new(&bin);
    cmd.args(["passphrase", "--words", &words.to_string(), "--json"]);
    if has_tpm2_getrandom() {
        cmd.args(["--mix-cmd", "/usr/local/bin/tpm2_getrandom 32"]);
    }
    let out = tokio::time::timeout(Duration::from_secs(12), cmd.output())
        .await
        .map_err(|_| ApiError::internal(anyhow::anyhow!("urandom-devd timed out")))?
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to run urandom-devd: {e}")))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(ApiError::internal(anyhow::anyhow!(
            "urandom-devd passphrase failed: {}",
            stderr.trim()
        )));
    }
    let parsed: Value = serde_json::from_slice(&out.stdout)?;
    Ok(Json(parsed))
}

async fn reseed_kernel_entropy(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let bin = urandom_devd_bin().ok_or_else(|| {
        ApiError::bad_request("urandom-devd is not installed on this NAS host")
    })?;
    let mut cmd = tokio::process::Command::new(&bin);
    cmd.args(["bytes", "64", "--raw"]);
    if has_tpm2_getrandom() {
        cmd.args(["--mix-cmd", "/usr/local/bin/tpm2_getrandom 32"]);
    }
    let out = tokio::time::timeout(Duration::from_secs(12), cmd.output())
        .await
        .map_err(|_| ApiError::internal(anyhow::anyhow!("urandom-devd timed out")))?
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to run urandom-devd: {e}")))?;

    if !out.status.success() || out.stdout.len() != 64 {
        return Err(ApiError::internal(anyhow::anyhow!(
            "urandom-devd did not return 64 raw entropy bytes (got {} bytes)",
            out.stdout.len()
        )));
    }

    // Feed 512 bits of conditioned wall-of-entropy directly into FreeBSD Fortuna (/dev/random)
    tokio::fs::write("/dev/random", &out.stdout)
        .await
        .map_err(|e| {
            ApiError::internal(anyhow::anyhow!(
                "Failed to write entropy bytes to /dev/random: {e}"
            ))
        })?;

    s.alerts
        .emit(
            "ENTROPY_KERNEL_RESEED",
            clusternas_core::AlertSeverity::Info,
            "entropy:kernel".to_string(),
            "Reseeded FreeBSD /dev/random from urandom-devd".to_string(),
            "Fed 64 conditioned bytes (512 bits) from the local urandom.ssh entropy wall (OS + CPU jitter + RDSEED + TPM 2.0) into the kernel Fortuna pool.".to_string(),
        )
        .await;

    Ok(Json(json!({
        "ok": true,
        "bytes_fed": 64,
        "message": "Fed 64 conditioned bytes (512 bits) from urandom-devd wall-of-entropy into FreeBSD /dev/random."
    })))
}

async fn harden_ssh_pq(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let dropin_content = concat!(
        "# Managed by ClusterNAS (urandom.ssh Post-Quantum OpenSSH Profile)\n",
        "KexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512,curve25519-sha256\n",
        "Ciphers chacha20-poly1305@openssh.com,aes256-gcm@openssh.com\n",
        "MACs hmac-sha2-512-etm@openssh.com,hmac-sha2-256-etm@openssh.com\n",
        "RekeyLimit 512M 1h\n"
    );

    tokio::fs::create_dir_all(SSH_PQ_DROPIN_DIR)
        .await
        .map_err(|e| {
            ApiError::internal(anyhow::anyhow!(
                "Failed to create {SSH_PQ_DROPIN_DIR}: {e}"
            ))
        })?;

    let orig_sshd_cfg = tokio::fs::read_to_string(SSHD_CONFIG_PATH)
        .await
        .map_err(|e| {
            ApiError::internal(anyhow::anyhow!(
                "Failed to read {SSHD_CONFIG_PATH}: {e}"
            ))
        })?;

    let include_line = "Include /etc/ssh/sshd_config.d/*.conf";
    let needs_include = !orig_sshd_cfg
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case(include_line));

    tokio::fs::write(SSH_PQ_DROPIN_PATH, dropin_content)
        .await
        .map_err(|e| {
            ApiError::internal(anyhow::anyhow!(
                "Failed to write {SSH_PQ_DROPIN_PATH}: {e}"
            ))
        })?;

    if needs_include {
        let updated_cfg = format!("{include_line}\n{orig_sshd_cfg}");
        tokio::fs::write(SSHD_CONFIG_PATH, updated_cfg)
            .await
            .map_err(|e| {
                ApiError::internal(anyhow::anyhow!(
                    "Failed to update {SSHD_CONFIG_PATH}: {e}"
                ))
            })?;
    }

    // Validate configuration with `sshd -t` BEFORE reloading (zero-lockout guarantee)
    let test_out = tokio::process::Command::new("sshd")
        .arg("-t")
        .output()
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to run sshd -t: {e}")))?;

    if !test_out.status.success() {
        // Roll back immediately
        let _ = tokio::fs::remove_file(SSH_PQ_DROPIN_PATH).await;
        if needs_include {
            let _ = tokio::fs::write(SSHD_CONFIG_PATH, &orig_sshd_cfg).await;
        }
        let stderr = String::from_utf8_lossy(&test_out.stderr);
        return Err(ApiError::internal(anyhow::anyhow!(
            "sshd -t validation failed (rolled back cleanly): {}",
            stderr.trim()
        )));
    }

    // Gracefully reload sshd (existing SSH sessions stay alive)
    let reload_out = tokio::process::Command::new("service")
        .args(["sshd", "reload"])
        .output()
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to reload sshd: {e}")))?;

    if !reload_out.status.success() {
        let stderr = String::from_utf8_lossy(&reload_out.stderr);
        return Err(ApiError::internal(anyhow::anyhow!(
            "sshd reload failed: {}",
            stderr.trim()
        )));
    }

    let posture = inspect_sshd_posture().await;
    s.alerts
        .emit(
            "SSH_PQ_HARDENED",
            clusternas_core::AlertSeverity::Info,
            "entropy:sshd".to_string(),
            "Applied Post-Quantum OpenSSH hardening profile".to_string(),
            format!(
                "Enabled ML-KEM-768 + sntrup761 hybrid KEX, removed legacy NIST curves/SHA-1 MACs, and enforced RekeyLimit {}.",
                posture.rekey_limit
            ),
        )
        .await;

    Ok(Json(json!({
        "ok": true,
        "ssh_pq": posture,
        "message": "Hardened OpenSSH with ML-KEM-768 + sntrup761 PQ KEX, AEAD ciphers, EtM MACs, and RekeyLimit 512M 1h."
    })))
}
