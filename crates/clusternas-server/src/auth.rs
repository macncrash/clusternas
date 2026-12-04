use crate::state::AppState;
use anyhow::{anyhow, bail, Result};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Duration, Utc};
use clusternas_core::{
    ip_matches_allowlist, AlertSeverity, AuthSource, PublicUserAccount, UserAccount, UserRole,
};
use clusternas_webdav::verify_password;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{info, warn};

pub const SESSION_COOKIE_NAME: &str = "cnas_session";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub token_id: String,
    pub username: String,
    pub role: UserRole,
    pub source: AuthSource,
    pub client_ip: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// Request extension populated by `auth_and_rbac_middleware` with the normalized peer IP.
#[derive(Debug, Clone, Copy)]
pub struct PeerIp(pub IpAddr);

/// Request extension populated by `auth_and_rbac_middleware` when authenticated.
#[derive(Debug, Clone)]
pub struct AuthContext {
    pub username: String,
    pub role: UserRole,
    pub source: AuthSource,
    pub client_ip: IpAddr,
}

#[derive(Clone, Default)]
pub struct SessionStore {
    sessions: Arc<RwLock<HashMap<String, SessionInfo>>>,
}

impl SessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn create(
        &self,
        username: String,
        role: UserRole,
        source: AuthSource,
        client_ip: IpAddr,
        ttl_hours: u64,
    ) -> (String, SessionInfo) {
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let token = hex::encode(raw);
        let now = Utc::now();
        let info = SessionInfo {
            token_id: token[..12].to_string(),
            username,
            role,
            source,
            client_ip: client_ip.to_string(),
            created_at: now,
            expires_at: now + Duration::hours(ttl_hours.clamp(1, 720) as i64),
        };
        self.sessions
            .write()
            .await
            .insert(token.clone(), info.clone());
        (token, info)
    }

    pub async fn validate(&self, token: &str) -> Option<SessionInfo> {
        let mut map = self.sessions.write().await;
        if let Some(sess) = map.get(token) {
            if sess.expires_at > Utc::now() {
                return Some(sess.clone());
            }
            map.remove(token);
        }
        None
    }

    pub async fn remove(&self, token: &str) {
        self.sessions.write().await.remove(token);
    }

    pub async fn revoke_all_except(&self, keep_token: Option<&str>) -> usize {
        let mut map = self.sessions.write().await;
        let before = map.len();
        if let Some(keep) = keep_token {
            map.retain(|k, _| k == keep);
        } else {
            map.clear();
        }
        before.saturating_sub(map.len())
    }

    pub async fn list_active(&self) -> Vec<SessionInfo> {
        let now = Utc::now();
        let mut map = self.sessions.write().await;
        map.retain(|_, s| s.expires_at > now);
        map.values().cloned().collect()
    }
}

pub fn extract_cookie(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

pub fn extract_bearer(headers: &axum::http::HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let stripped = raw.strip_prefix("Bearer ").or_else(|| raw.strip_prefix("bearer "))?;
    let tok = stripped.trim();
    if tok.is_empty() {
        None
    } else {
        Some(tok.to_string())
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn verify_api_bearer_token(token: &str, expected_sha256_hex: Option<&str>) -> bool {
    let Some(expected) = expected_sha256_hex else {
        return false;
    };
    if expected.is_empty() || expected == "<REDACTED>" {
        return false;
    }
    let digest = hex::encode(Sha256::digest(token.as_bytes()));
    constant_time_eq(digest.as_bytes(), expected.trim().as_bytes())
}

pub fn normalize_peer_ip(peer: Option<ConnectInfo<SocketAddr>>) -> IpAddr {
    match peer {
        Some(ConnectInfo(addr)) => match addr.ip() {
            IpAddr::V6(v6) => v6
                .to_ipv4_mapped()
                .map(IpAddr::V4)
                .unwrap_or(IpAddr::V6(v6)),
            v4 => v4,
        },
        None => IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
    }
}

pub fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().map(|v4| v4.is_loopback()).unwrap_or(false),
    }
}

/// Authenticate username + password against ClusterNAS users or FreeBSD `/etc/master.passwd`.
pub async fn authenticate_credentials(
    state: &AppState,
    username: &str,
    password: &str,
) -> Result<(UserRole, AuthSource)> {
    let username = username.trim();
    if username.is_empty() || password.is_empty() {
        bail!("Username and password are required");
    }

    let cfg = state.config.read().await.clone();

    // 1. Check explicitly configured ClusterNAS account first
    if let Some(account) = cfg.access.users.iter().find(|u| u.username == username) {
        if !account.enabled {
            bail!("Account '{username}' is disabled");
        }
        match account.source {
            AuthSource::LocalVault => {
                if verify_password(password, &account.password_hash) {
                    return Ok((account.role, AuthSource::LocalVault));
                }
                bail!("Invalid username or password");
            }
            AuthSource::SystemBsd => {
                if !cfg.access.allow_bsd_system_auth {
                    bail!("FreeBSD local system authentication is disabled by policy");
                }
                if verify_freebsd_password(username, password)? {
                    return Ok((account.role, AuthSource::SystemBsd));
                }
                bail!("Invalid FreeBSD system credentials");
            }
        }
    }

    // 2. Fallback: FreeBSD `wheel` group admin login when `allow_bsd_system_auth && bsd_wheel_is_admin`
    if cfg.access.allow_bsd_system_auth && cfg.access.bsd_wheel_is_admin {
        if is_freebsd_wheel_member(username) && verify_freebsd_password(username, password)? {
            return Ok((UserRole::Admin, AuthSource::SystemBsd));
        }
    }

    bail!("Invalid username or password")
}

/// Verify a password against FreeBSD `/etc/master.passwd` via libc/libcrypt `crypt(3)`.
#[cfg(target_os = "freebsd")]
pub fn verify_freebsd_password(username: &str, password: &str) -> Result<bool> {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;

    #[link(name = "crypt")]
    extern "C" {
        fn crypt(key: *const c_char, setting: *const c_char) -> *const c_char;
    }

    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Ok(false);
    }

    let raw = std::fs::read_to_string("/etc/master.passwd")
        .map_err(|e| anyhow!("Cannot read /etc/master.passwd (requires root): {e}"))?;

    let mut hash_opt: Option<&str> = None;
    for line in raw.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut parts = line.split(':');
        if let (Some(u), Some(h)) = (parts.next(), parts.next()) {
            if u == username {
                hash_opt = Some(h);
                break;
            }
        }
    }

    let Some(stored_hash) = hash_opt else {
        return Ok(false);
    };

    // Reject locked, disabled, or passwordless accounts
    if stored_hash.is_empty()
        || stored_hash == "*"
        || stored_hash.starts_with('*')
        || stored_hash.starts_with('!')
    {
        return Ok(false);
    }

    let c_pass = CString::new(password).map_err(|_| anyhow!("Password contains NUL byte"))?;
    let c_salt = CString::new(stored_hash).map_err(|_| anyhow!("Invalid stored hash"))?;

    let computed = unsafe {
        let ptr = crypt(c_pass.as_ptr(), c_salt.as_ptr());
        if ptr.is_null() {
            return Ok(false);
        }
        CStr::from_ptr(ptr).to_bytes().to_vec()
    };

    Ok(constant_time_eq(&computed, stored_hash.as_bytes()))
}

#[cfg(not(target_os = "freebsd"))]
pub fn verify_freebsd_password(_username: &str, _password: &str) -> Result<bool> {
    Ok(false)
}

pub fn is_freebsd_wheel_member(username: &str) -> bool {
    if username == "root" {
        return true;
    }
    let out = std::process::Command::new("id")
        .args(["-Gn", username])
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .split_whitespace()
            .any(|g| g == "wheel"),
        _ => false,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LocalBsdUser {
    pub username: String,
    pub uid: u32,
    pub in_wheel: bool,
}

/// Enumerate human FreeBSD local accounts (root or uid >= 1000 with interactive shell) for easy UI mapping.
pub fn list_freebsd_local_users() -> Vec<LocalBsdUser> {
    let Ok(raw) = std::fs::read_to_string("/etc/passwd") else {
        return vec![];
    };
    let mut users = Vec::new();
    for line in raw.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split(':').collect();
        if cols.len() < 7 {
            continue;
        }
        let uname = cols[0];
        let Ok(uid) = cols[2].parse::<u32>() else {
            continue;
        };
        let shell = cols[6];
        if shell.ends_with("nologin") || shell.ends_with("false") {
            continue;
        }
        if uname == "root" || (uid >= 1000 && uid < 65000) {
            users.push(LocalBsdUser {
                username: uname.to_string(),
                uid,
                in_wheel: is_freebsd_wheel_member(uname),
            });
        }
    }
    users
}

fn is_public_auth_route(path: &str) -> bool {
    matches!(
        path,
        "/api/auth/status" | "/api/auth/login" | "/api/auth/logout" | "/api/auth/setup"
    )
}

fn requires_admin_role(method: &Method, path: &str) -> bool {
    if path.starts_with("/api/access") {
        return true;
    }
    if path.starts_with("/api/keyvault") && *method != Method::GET {
        return true;
    }
    if path == "/api/entropy/reseed-kernel" || path == "/api/entropy/harden-ssh" {
        return true;
    }
    if path.starts_with("/api/apps/") && *method != Method::GET {
        return true;
    }
    if path == "/api/forge/repo" && *method == Method::DELETE {
        return true;
    }
    if path == "/api/keyvault/boot-migration/plan" {
        return true;
    }
    if path.starts_with("/api/disks/") && path.ends_with("/wipe") {
        return true;
    }
    if path == "/api/pools" && *method == Method::POST {
        return true;
    }
    if path.starts_with("/api/pools/") && *method == Method::DELETE {
        return true;
    }
    if path == "/api/datasets" && *method == Method::DELETE {
        return true;
    }
    if path.starts_with("/api/protocols/") && *method == Method::POST {
        return true;
    }
    if path == "/api/afs" && *method == Method::PUT {
        return true;
    }
    if path == "/api/config/restore" || path == "/api/config/export" {
        return true;
    }
    false
}

fn requires_write_role(method: &Method, path: &str) -> bool {
    if *method == Method::GET || *method == Method::HEAD || *method == Method::OPTIONS {
        return false;
    }
    // Agent chat handles read-only vs mutating gating internally per-role
    if path == "/api/agent/chat" {
        return false;
    }
    true
}

/// Axum middleware enforcing Web/API IP allowlist, Session/Bearer authentication, and RBAC roles.
pub async fn auth_and_rbac_middleware(
    State(state): State<Arc<AppState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().copied();
    let ip = normalize_peer_ip(peer);
    req.extensions_mut().insert(PeerIp(ip));
    let path = req.uri().path().to_string();
    let method = req.method().clone();

    let cfg = state.config.read().await.clone();

    // 1. Optional Web/API IP Allowlist (always allows loopback as anti-lockout safety hatch)
    if cfg.access.web_ip_whitelist_enabled
        && !is_loopback_ip(ip)
        && !ip_matches_allowlist(ip, &cfg.access.web_allowed_cidrs)
    {
        warn!(%ip, %path, "Blocked Web/API request outside IP allowlist");
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": format!("Client IP {ip} is not permitted by the ClusterNAS Web/API IP allowlist")
            })),
        )
            .into_response();
    }

    // 2. Public auth routes pass through (still attach AuthContext if already signed in)
    let auth_ctx = resolve_auth_context(&state, &cfg, req.headers(), ip).await;
    if let Some(ctx) = &auth_ctx {
        req.extensions_mut().insert(ctx.clone());
    }

    if is_public_auth_route(&path) {
        return next.run(req).await;
    }

    // 3. Enforce authentication when enabled
    if cfg.access.auth_enabled {
        let Some(ctx) = auth_ctx else {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "Authentication required" })),
            )
                .into_response();
        };

        // 4. Enforce RBAC roles
        if requires_admin_role(&method, &path) && !ctx.role.is_admin() {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": format!("Admin role required for {} {} (current role: {:?})", method, path, ctx.role)
                })),
            )
                .into_response();
        }

        if requires_write_role(&method, &path) && !ctx.role.can_write() {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": format!("Read-Write or Admin role required for {} {} (current role: {:?})", method, path, ctx.role)
                })),
            )
                .into_response();
        }
    }

    next.run(req).await
}

/// Axum middleware enforcing MCP IP allowlist + optional Bearer Token on `/mcp`, `/mcp/sse`, `/mcp/info`.
pub async fn mcp_security_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().copied();
    let ip = normalize_peer_ip(peer);
    let path = req.uri().path().to_string();
    let cfg = state.config.read().await.clone();

    if cfg.access.mcp_ip_whitelist_enabled && !ip_matches_allowlist(ip, &cfg.access.mcp_allowed_cidrs)
    {
        warn!(%ip, %path, "Blocked MCP request from unauthorized IP");
        state
            .alerts
            .emit(
                "MCP_IP_BLOCKED",
                AlertSeverity::Warning,
                format!("mcp:{ip}"),
                format!("Blocked MCP connection from {ip}"),
                format!(
                    "Client IP {ip} attempted to access {path} but is not in the MCP IP allowlist."
                ),
            )
            .await;
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32001,
                    "message": format!("Forbidden: client IP {ip} is not in the ClusterNAS MCP IP allowlist")
                }
            })),
        )
            .into_response();
    }

    if cfg.access.mcp_require_token && !is_loopback_ip(ip) {
        let valid_bearer = extract_bearer(req.headers())
            .map(|tok| verify_api_bearer_token(&tok, cfg.server.api_token_hash.as_deref()))
            .unwrap_or(false);
        if !valid_bearer {
            warn!(%ip, %path, "Rejected MCP request missing valid Bearer token");
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {
                        "code": -32001,
                        "message": "Unauthorized: valid MCP Bearer token required"
                    }
                })),
            )
                .into_response();
        }
    }

    next.run(req).await
}

pub async fn resolve_auth_context(
    state: &AppState,
    cfg: &clusternas_core::ClusterConfig,
    headers: &axum::http::HeaderMap,
    ip: IpAddr,
) -> Option<AuthContext> {
    if let Some(tok) = extract_cookie(headers, SESSION_COOKIE_NAME) {
        if let Some(sess) = state.sessions.validate(&tok).await {
            return Some(AuthContext {
                username: sess.username,
                role: sess.role,
                source: sess.source,
                client_ip: ip,
            });
        }
    }

    if let Some(tok) = extract_bearer(headers) {
        if let Some(sess) = state.sessions.validate(&tok).await {
            return Some(AuthContext {
                username: sess.username,
                role: sess.role,
                source: sess.source,
                client_ip: ip,
            });
        }
        if verify_api_bearer_token(&tok, cfg.server.api_token_hash.as_deref()) {
            return Some(AuthContext {
                username: "api-token".into(),
                role: UserRole::Admin,
                source: AuthSource::LocalVault,
                client_ip: ip,
            });
        }
    }

    None
}

pub fn ensure_at_least_one_admin(users: &[UserAccount], allow_bsd_wheel: bool) -> Result<()> {
    let active_admins = users
        .iter()
        .filter(|u| u.enabled && u.role == UserRole::Admin)
        .count();
    if active_admins == 0 && !allow_bsd_wheel {
        bail!("Cannot remove or demote the last active Admin account while FreeBSD wheel login is disabled");
    }
    Ok(())
}

pub fn make_session_cookie(token: &str, ttl_hours: u64, secure: bool) -> String {
    let max_age = ttl_hours.clamp(1, 720) * 3600;
    if secure {
        format!(
            "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}; Secure"
        )
    } else {
        format!("{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}")
    }
}

pub fn clear_session_cookie() -> String {
    format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0")
}

pub fn public_users(users: &[UserAccount]) -> Vec<PublicUserAccount> {
    users.iter().map(PublicUserAccount::from).collect()
}

pub fn validate_username(raw: &str) -> Result<String> {
    let u = raw.trim();
    if u.len() < 2 || u.len() > 32 {
        return Err(anyhow!("Username must be between 2 and 32 characters"));
    }
    if !u
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(anyhow!(
            "Username may only contain letters, digits, '_', '-', and '.'"
        ));
    }
    info!(username = %u, "validated account username");
    Ok(u.to_string())
}
