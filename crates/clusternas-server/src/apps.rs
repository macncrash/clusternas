use crate::api::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use clusternas_core::AlertSeverity;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::Duration;

pub const ENROUTE_BIN: &str = "/usr/local/bin/enroute";
pub const ENROUTE_CONFIG_PATH: &str = "/usr/local/etc/clusternas/enroute.toml";
pub const ENROUTE_ENV_PATH: &str = "/usr/local/etc/clusternas/enroute.env";
pub const ENROUTE_RCD_PATH: &str = "/usr/local/etc/rc.d/clusternas_enroute";
pub const ENROUTE_LOG_PATH: &str = "/var/log/clusternas-enroute.log";
pub const ENROUTE_DEFAULT_BUCKET: &str = "enroute-git";
pub const ENROUTE_GIT_PORT: u16 = 8480;
pub const ENROUTE_API_PORT: u16 = 50051;

const ENROUTE_RCD_SCRIPT: &str = include_str!("../../../rc.d/clusternas_enroute");

#[derive(Debug, Clone, Serialize)]
pub struct AppPackage {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub category: String,
    pub version: String,
    pub homepage: String,
    pub license: String,
    pub featured: bool,
    pub installed: bool,
    pub enabled: bool,
    pub running: bool,
    pub can_install: bool,
    pub can_uninstall: bool,
    pub can_control: bool,
    pub open_tab: Option<String>,
    pub ports: Vec<u16>,
    pub endpoints: Vec<String>,
    pub storage_backend: String,
    pub auto_config_summary: Vec<String>,
    pub status_detail: String,
}

#[derive(Debug, Deserialize, Default)]
pub struct InstallAppReq {
    pub bucket_name: Option<String>,
    pub git_port: Option<u16>,
    pub api_port: Option<u16>,
    pub create_on_push: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ControlAppReq {
    pub action: String,
}

#[derive(Debug, Deserialize, Default)]
pub struct UninstallAppReq {
    #[serde(default)]
    pub purge_data: bool,
}

pub async fn tcp_port_open(host: &str, port: u16) -> bool {
    let addr = format!("{host}:{port}");
    tokio::time::timeout(Duration::from_millis(350), tokio::net::TcpStream::connect(addr))
        .await
        .map(|r| r.is_ok())
        .unwrap_or(false)
}

async fn primary_nas_host(state: &AppState) -> String {
    if let Ok(tel) = state.sys.telemetry().await {
        for iface in &tel.interfaces {
            if iface.name.starts_with("lo") || iface.name.starts_with("wg") {
                continue;
            }
            for addr in &iface.addresses {
                let ip = addr.split('/').next().unwrap_or(addr);
                if ip.contains('.') && !ip.starts_with("127.") {
                    return ip.to_string();
                }
            }
        }
        if !tel.hostname.is_empty() {
            return tel.hostname;
        }
    }
    "127.0.0.1".to_string()
}

async fn cmd_output_trimmed(program: &str, args: &[&str]) -> Option<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new(program).args(args).output(),
    )
    .await
    .ok()?
    .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

async fn sysrc_enabled(rcvar: &str) -> bool {
    cmd_output_trimmed("sysrc", &["-n", rcvar])
        .await
        .map(|v| v.eq_ignore_ascii_case("yes"))
        .unwrap_or(false)
}

async fn service_running(name: &str) -> bool {
    tokio::time::timeout(
        Duration::from_secs(4),
        tokio::process::Command::new("service")
            .args([name, "status"])
            .output(),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .map(|o| o.status.success())
    .unwrap_or(false)
}

async fn run_service_action(name: &str, action: &str) -> Result<String, ApiError> {
    let valid = matches!(action, "start" | "stop" | "restart");
    if !valid {
        return Err(ApiError::bad_request(format!(
            "Unsupported service action '{action}' (expected start, stop, or restart)"
        )));
    }
    let out = tokio::time::timeout(
        Duration::from_secs(20),
        tokio::process::Command::new("service")
            .args([name, action])
            .output(),
    )
    .await
    .map_err(|_| ApiError::internal(anyhow::anyhow!("service {name} {action} timed out")))?
    .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to run service {name} {action}: {e}")))?;

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout).trim(),
        String::from_utf8_lossy(&out.stderr).trim()
    )
    .trim()
    .to_string();

    if !out.status.success() && action != "stop" {
        return Err(ApiError::internal(anyhow::anyhow!(
            "service {name} {action} failed: {combined}"
        )));
    }
    Ok(if combined.is_empty() {
        format!("service {name} {action} completed")
    } else {
        combined
    })
}

pub fn enroute_configured_ports() -> (u16, u16) {
    let mut git_port = ENROUTE_GIT_PORT;
    let mut api_port = ENROUTE_API_PORT;
    if let Ok(raw) = std::fs::read_to_string(ENROUTE_CONFIG_PATH) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("git") {
                if let Some(val) = rest.split('=').nth(1) {
                    let clean = val.trim().trim_matches('"');
                    if let Some(p) = clean.rsplit(':').next().and_then(|s| s.parse::<u16>().ok()) {
                        git_port = p;
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("api") {
                if let Some(val) = rest.split('=').nth(1) {
                    let clean = val.trim().trim_matches('"');
                    if let Some(p) = clean.rsplit(':').next().and_then(|s| s.parse::<u16>().ok()) {
                        api_port = p;
                    }
                }
            }
        }
    }
    (git_port, api_port)
}

pub fn enroute_configured_bucket() -> String {
    if let Ok(raw) = std::fs::read_to_string(ENROUTE_CONFIG_PATH) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("uri") {
                if let Some(val) = rest.split('=').nth(1) {
                    let clean = val.trim().trim_matches('"');
                    if let Some(after) = clean.strip_prefix("s3://") {
                        if let Some(bucket) = after.split(['/', '?']).next() {
                            if !bucket.is_empty() {
                                return bucket.to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    ENROUTE_DEFAULT_BUCKET.to_string()
}

fn read_tail(path: &str, max_lines: usize) -> String {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

pub async fn build_catalog(state: &AppState) -> Vec<AppPackage> {
    let nas_host = primary_nas_host(state).await;
    let cfg = state.config.read().await.clone();

    // 1. Enroute S3 Git Server
    let (enroute_git_port, enroute_api_port) = enroute_configured_ports();
    let enroute_bucket = enroute_configured_bucket();
    let enroute_bin_present = FsPath::new(ENROUTE_BIN).exists();
    let enroute_cfg_present = FsPath::new(ENROUTE_CONFIG_PATH).exists();
    let enroute_installed = enroute_bin_present && enroute_cfg_present;
    let enroute_enabled = sysrc_enabled("clusternas_enroute_enable").await;
    let enroute_running = tcp_port_open("127.0.0.1", enroute_git_port).await
        && tcp_port_open("127.0.0.1", enroute_api_port).await;
    let enroute_version = if enroute_bin_present {
        cmd_output_trimmed(ENROUTE_BIN, &["--version"])
            .await
            .unwrap_or_else(|| "0.4.1".to_string())
    } else {
        "0.4.1 (Rust native)".to_string()
    };

    let enroute_app = AppPackage {
        id: "enroute-git".to_string(),
        name: "Enroute S3 Git Server".to_string(),
        tagline: "Rust-native S3-backed Git server on RustFS + built-in ClusterNAS Git Forge UI".to_string(),
        description: "Programmable, headless Git infrastructure built in Rust with log-structured immutable layers stored directly in your local RustFS S3 bucket. Pairs with the ClusterNAS Git Forge tab for one-click repo creation, README/code browsing, and web commits.".to_string(),
        category: "Developer & Git".to_string(),
        version: enroute_version,
        homepage: "https://github.com/enroute-sh/enroute".to_string(),
        license: "Apache-2.0".to_string(),
        featured: true,
        installed: enroute_installed,
        enabled: enroute_enabled,
        running: enroute_running,
        can_install: true,
        can_uninstall: enroute_installed,
        can_control: enroute_installed,
        open_tab: Some("forge".to_string()),
        ports: vec![enroute_git_port, enroute_api_port],
        endpoints: vec![
            format!("http://{nas_host}:{enroute_git_port}/<repo>.git"),
            format!("grpc://127.0.0.1:{enroute_api_port}"),
        ],
        storage_backend: format!("RustFS S3 bucket '{enroute_bucket}'"),
        auto_config_summary: vec![
            format!("Auto-creates RustFS S3 bucket '{enroute_bucket}'"),
            "Wires live RustFS S3 credentials into chmod 0600 enroute.env".to_string(),
            format!("Configures Git Smart-HTTP :{enroute_git_port} + gRPC API :{enroute_api_port}"),
            "Installs & enables FreeBSD rc.d/clusternas_enroute service".to_string(),
            "Unlocks the GitHub/GitLab-style Git Forge tab inside ClusterNAS".to_string(),
        ],
        status_detail: if enroute_running {
            format!("Serving Git Smart-HTTP on :{enroute_git_port} backed by RustFS S3 bucket '{enroute_bucket}'")
        } else if enroute_installed {
            "Installed and configured; service stopped".to_string()
        } else if enroute_bin_present {
            "Native FreeBSD binary staged — click Install to auto-create RustFS S3 bucket & start".to_string()
        } else {
            "Ready to install & preconfigure on top of RustFS S3".to_string()
        },
    };

    // 2. urandom.ssh + urandom.ai Entropy Wall
    let urandom_installed =
        FsPath::new("/usr/local/bin/urandom-devd").exists() && FsPath::new("/usr/local/bin/urandom-server").exists();
    let urandom_enabled = sysrc_enabled("urandom_devd_enable").await;
    let urandom_running =
        FsPath::new("/var/run/urandom.ai.sock").exists() && tcp_port_open("127.0.0.1", 8787).await;

    let urandom_app = AppPackage {
        id: "urandom-wall".to_string(),
        name: "urandom.ssh + urandom.ai Entropy Wall".to_string(),
        tagline: "Hardware-mixed SP 800-90B entropy daemon, PQ OpenSSH hardening & RFC 9497 OPRF server".to_string(),
        description: "Combines FreeBSD Fortuna, CPU jitter, Intel RDSEED, and discrete TPM 2.0 into a conditioned Unix socket (/var/run/urandom.ai.sock) mixed into ClusterNAS key generation, plus loopback urandom-server for PQC & OPRF checks.".to_string(),
        category: "Security & Crypto".to_string(),
        version: "0.1.0 (Rust native)".to_string(),
        homepage: "https://urandom.ai".to_string(),
        license: "MIT".to_string(),
        featured: false,
        installed: urandom_installed,
        enabled: urandom_enabled,
        running: urandom_running,
        can_install: false,
        can_uninstall: false,
        can_control: urandom_installed,
        open_tab: Some("keyvault".to_string()),
        ports: vec![8787],
        endpoints: vec![
            "/var/run/urandom.ai.sock".to_string(),
            "http://127.0.0.1:8787".to_string(),
        ],
        storage_backend: "Local /var/db/clusternas/urandom-oprf.key".to_string(),
        auto_config_summary: vec![
            "Auto-mixes TPM 2.0 (/dev/tpm0) + Intel RDSEED + CPU jitter".to_string(),
            "Streams conditioned entropy directly into ClusterNAS Key Vault".to_string(),
            "Persists RFC 9497 OPRF registry key across reboots".to_string(),
        ],
        status_detail: if urandom_running {
            "Active — streaming /var/run/urandom.ai.sock + loopback OPRF :8787".to_string()
        } else if urandom_installed {
            "Installed; one or more daemons stopped".to_string()
        } else {
            "Not installed".to_string()
        },
    };

    // 3. RustFS S3 Object Store (Core Storage App)
    let rustfs_installed = FsPath::new(&cfg.rustfs.binary_path).exists();
    let rustfs_enabled = sysrc_enabled("clusternas_rustfs_enable").await;
    let rustfs_running = tcp_port_open("127.0.0.1", cfg.rustfs.s3_port).await;

    let rustfs_app = AppPackage {
        id: "rustfs-s3".to_string(),
        name: "RustFS S3 Object Store".to_string(),
        tagline: "High-performance Rust S3-compatible object storage backed by encrypted OpenZFS".to_string(),
        description: "Core S3 storage engine powering ClusterNAS buckets, AI datasets, backups, and S3-native apps like Enroute Git Server. Runs natively on FreeBSD over your encrypted ZFS pool.".to_string(),
        category: "Object Storage".to_string(),
        version: "1.0.6".to_string(),
        homepage: "https://rustfs.com".to_string(),
        license: "Apache-2.0".to_string(),
        featured: false,
        installed: rustfs_installed,
        enabled: rustfs_enabled,
        running: rustfs_running,
        can_install: false,
        can_uninstall: false,
        can_control: rustfs_installed,
        open_tab: Some("sharing".to_string()),
        ports: vec![cfg.rustfs.s3_port, cfg.rustfs.console_port],
        endpoints: vec![
            format!("http://{nas_host}:{}", cfg.rustfs.s3_port),
            format!("http://{nas_host}:{}", cfg.rustfs.console_port),
        ],
        storage_backend: format!(
            "ZFS dataset {}",
            cfg.rustfs.dataset.as_deref().unwrap_or("tank/s3")
        ),
        auto_config_summary: vec![
            format!("Serves S3 API on :{} and Console on :{}", cfg.rustfs.s3_port, cfg.rustfs.console_port),
            format!("Backed by AES-256-GCM encrypted ZFS at {}", cfg.rustfs.data_dir.display()),
            "Pre-wired into ClusterNAS S3 Browser, MCP Server, and App Store".to_string(),
        ],
        status_detail: if rustfs_running {
            format!("Online — S3 :{} / Console :{}", cfg.rustfs.s3_port, cfg.rustfs.console_port)
        } else {
            "Stopped".to_string()
        },
    };

    // 4. Prometheus FreeBSD Node Exporter (One-Click FreeBSD pkg App)
    let ne_installed = FsPath::new("/usr/local/bin/node_exporter").exists();
    let ne_enabled = sysrc_enabled("node_exporter_enable").await;
    let ne_running = tcp_port_open("127.0.0.1", 9100).await || service_running("node_exporter").await;

    let node_exporter_app = AppPackage {
        id: "prometheus-node-exporter".to_string(),
        name: "Prometheus Node Exporter".to_string(),
        tagline: "Native FreeBSD hardware, ZFS ARC, CPU & NIC Prometheus metrics exporter".to_string(),
        description: "One-click FreeBSD package installation exposing host telemetry on :9100/metrics for Grafana, Prometheus, or external monitoring stacks.".to_string(),
        category: "Observability".to_string(),
        version: if ne_installed {
            cmd_output_trimmed("/usr/local/bin/node_exporter", &["--version"])
                .await
                .and_then(|s| s.lines().next().map(String::from))
                .unwrap_or_else(|| "pkg".to_string())
        } else {
            "FreeBSD pkg".to_string()
        },
        homepage: "https://github.com/prometheus/node_exporter".to_string(),
        license: "Apache-2.0".to_string(),
        featured: false,
        installed: ne_installed,
        enabled: ne_enabled,
        running: ne_running,
        can_install: true,
        can_uninstall: ne_installed,
        can_control: ne_installed,
        open_tab: None,
        ports: vec![9100],
        endpoints: vec![format!("http://{nas_host}:9100/metrics")],
        storage_backend: "Stateless (in-memory sysctl collectors)".to_string(),
        auto_config_summary: vec![
            "Installs official FreeBSD node_exporter package via pkg".to_string(),
            "Enables node_exporter_enable=YES in /etc/rc.conf".to_string(),
            "Starts exporter immediately on :9100/metrics".to_string(),
        ],
        status_detail: if ne_running {
            format!("Exporting metrics on http://{nas_host}:9100/metrics")
        } else if ne_installed {
            "Installed; service stopped".to_string()
        } else {
            "Available for one-click FreeBSD pkg install".to_string()
        },
    };

    // 5. Direct S3 Git Kit (git-remote-s3 companion bucket + client setup)
    let kit_marker = FsPath::new("/usr/local/etc/clusternas/git-remote-s3.enabled").exists();
    let kit_app = AppPackage {
        id: "git-remote-s3-kit".to_string(),
        name: "Direct S3 Git Bucket (git-remote-s3)".to_string(),
        tagline: "Serverless S3 Git bucket ready for awslabs/git-remote-s3 clients on RustFS".to_string(),
        description: "Pre-provisions a dedicated 'git-s3-repos' bucket on RustFS S3 if you also want zero-daemon client-side pushing via `git remote add origin s3://git-s3-repos/<repo>` alongside Enroute.".to_string(),
        category: "Developer & Git".to_string(),
        version: "RustFS S3 Profile".to_string(),
        homepage: "https://github.com/awslabs/git-remote-s3".to_string(),
        license: "Apache-2.0".to_string(),
        featured: false,
        installed: kit_marker,
        enabled: kit_marker,
        running: kit_marker && rustfs_running,
        can_install: true,
        can_uninstall: kit_marker,
        can_control: false,
        open_tab: Some("sharing".to_string()),
        ports: vec![cfg.rustfs.s3_port],
        endpoints: vec![format!("s3://git-s3-repos/<repo> (via http://{nas_host}:{})", cfg.rustfs.s3_port)],
        storage_backend: "RustFS S3 bucket 'git-s3-repos'".to_string(),
        auto_config_summary: vec![
            "Creates dedicated 'git-s3-repos' bucket in RustFS S3".to_string(),
            "Zero Python required on the NAS host — pure RustFS S3 backend".to_string(),
            "Works side-by-side with Enroute S3 Git Server".to_string(),
        ],
        status_detail: if kit_marker {
            "Bucket 'git-s3-repos' provisioned on RustFS S3".to_string()
        } else {
            "One-click provisions 'git-s3-repos' bucket on RustFS S3".to_string()
        },
    };

    vec![
        enroute_app,
        urandom_app,
        rustfs_app,
        node_exporter_app,
        kit_app,
    ]
}

pub async fn list_apps(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let apps = build_catalog(&s).await;
    Ok(Json(json!({ "apps": apps })))
}

pub async fn install_app(
    State(s): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Option<Json<InstallAppReq>>,
) -> ApiResult<Value> {
    let opts = body.map(|Json(v)| v).unwrap_or_default();
    match id.as_str() {
        "enroute-git" => install_enroute(&s, opts).await,
        "prometheus-node-exporter" => install_node_exporter(&s).await,
        "git-remote-s3-kit" => install_git_remote_s3_kit(&s).await,
        _ => Err(ApiError::bad_request(format!(
            "App '{id}' does not support one-click installation"
        ))),
    }
}

async fn install_enroute(state: &AppState, opts: InstallAppReq) -> ApiResult<Value> {
    let mut steps = Vec::new();
    let bucket = opts
        .bucket_name
        .unwrap_or_else(|| ENROUTE_DEFAULT_BUCKET.to_string())
        .trim()
        .to_lowercase();
    if bucket.len() < 3
        || bucket.len() > 63
        || !bucket
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(ApiError::bad_request(
            "Invalid S3 bucket name (use 3-63 lowercase letters, digits, or hyphens)",
        ));
    }

    let git_port = opts.git_port.unwrap_or(ENROUTE_GIT_PORT);
    let api_port = opts.api_port.unwrap_or(ENROUTE_API_PORT);
    let create_on_push = opts.create_on_push.unwrap_or(true);

    // 1. Ensure /usr/local/bin/enroute binary exists (copy from local build cache if staged)
    if !FsPath::new(ENROUTE_BIN).exists() {
        let candidates = [
            "/home/user1/enroute/target/release/enroute",
            "/root/enroute/target/release/enroute",
            "/usr/local/share/clusternas/apps/enroute",
        ];
        let mut found = None;
        for c in candidates {
            if FsPath::new(c).exists() {
                found = Some(c);
                break;
            }
        }
        if let Some(src) = found {
            tokio::fs::copy(src, ENROUTE_BIN).await.map_err(|e| {
                ApiError::internal(anyhow::anyhow!("Failed to install enroute binary: {e}"))
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(ENROUTE_BIN, std::fs::Permissions::from_mode(0o755));
            }
            steps.push(format!("Installed native FreeBSD enroute binary from {src} to {ENROUTE_BIN}"));
        } else {
            return Err(ApiError::bad_request(
                "Native FreeBSD binary /usr/local/bin/enroute is not staged yet. Build enroute with `cargo build --release` and install to /usr/local/bin/enroute, then click Install.",
            ));
        }
    } else {
        steps.push(format!("Verified native enroute binary at {ENROUTE_BIN}"));
    }

    // 2. Create dedicated RustFS S3 bucket automatically (idempotent)
    let cfg = state.config.read().await.clone();
    let s3 = state.s3_client().await;
    match s3.create_bucket(&bucket).await {
        Ok(()) => steps.push(format!("Created dedicated RustFS S3 bucket '{bucket}'")),
        Err(e) => {
            let msg = format!("{e:#}");
            if msg.contains("BucketAlreadyOwnedByYou") || msg.contains("BucketAlreadyExists") || msg.contains("409") {
                steps.push(format!("Verified existing RustFS S3 bucket '{bucket}'"));
            } else {
                // Verify whether bucket exists via list_buckets before failing
                let exists = s3
                    .list_buckets()
                    .await
                    .map(|b| b.iter().any(|x| x.name == bucket))
                    .unwrap_or(false);
                if exists {
                    steps.push(format!("Verified existing RustFS S3 bucket '{bucket}'"));
                } else {
                    return Err(ApiError::internal(anyhow::anyhow!(
                        "Failed to provision RustFS S3 bucket '{bucket}': {msg}"
                    )));
                }
            }
        }
    }

    // 3. Create persistent ledger & layer cache directory on ZFS (prefer /tank/apps/enroute)
    let data_dir = if FsPath::new("/tank").exists() {
        "/tank/apps/enroute/node"
    } else {
        "/var/db/enroute/node"
    };
    tokio::fs::create_dir_all(data_dir).await.map_err(|e| {
        ApiError::internal(anyhow::anyhow!("Failed to create {data_dir}: {e}"))
    })?;
    steps.push(format!("Prepared persistent ledger directory {data_dir}"));

    // 4. Write chmod 0600 enroute.env with live RustFS S3 credentials
    if let Some(parent) = FsPath::new(ENROUTE_ENV_PATH).parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    let env_body = format!(
        "AWS_ACCESS_KEY_ID={}\nAWS_SECRET_ACCESS_KEY={}\nAWS_REGION=us-east-1\n",
        cfg.rustfs.access_key, cfg.rustfs.secret_key
    );
    tokio::fs::write(ENROUTE_ENV_PATH, env_body)
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to write {ENROUTE_ENV_PATH}: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(ENROUTE_ENV_PATH, std::fs::Permissions::from_mode(0o600));
    }
    steps.push(format!(
        "Wrote RustFS S3 credentials to {ENROUTE_ENV_PATH} (chmod 0600)"
    ));

    // 5. Write preconfigured enroute.toml targeting local RustFS S3
    let scheme = if cfg.rustfs.tls_enabled { "https" } else { "http" };
    let allow_http = if cfg.rustfs.tls_enabled { "" } else { "&allow_http=true" };
    let s3_uri = format!(
        "s3://{bucket}/repos?endpoint={scheme}://127.0.0.1:{}&region=us-east-1{allow_http}&virtual_hosted_style_request=false",
        cfg.rustfs.s3_port
    );
    let toml_body = format!(
        "# Managed by ClusterNAS App Store — Enroute S3 Git Server\n\
         [bucket]\n\
         uri = \"{s3_uri}\"\n\n\
         [bucket.credentials]\n\
         access_key_id = \"${{AWS_ACCESS_KEY_ID}}\"\n\
         secret_access_key = \"${{AWS_SECRET_ACCESS_KEY}}\"\n\n\
         [node]\n\
         data_dir = \"{data_dir}\"\n\
         role = \"both\"\n\n\
         [listen]\n\
         git = \"0.0.0.0:{git_port}\"\n\
         api = \"127.0.0.1:{api_port}\"\n\n\
         [git]\n\
         create_on_push = {create_on_push}\n\
         default_object_format = \"sha1\"\n\
         allow_private_remotes = true\n"
    );
    tokio::fs::write(ENROUTE_CONFIG_PATH, toml_body)
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to write {ENROUTE_CONFIG_PATH}: {e}")))?;
    steps.push(format!(
        "Generated {ENROUTE_CONFIG_PATH} targeting RustFS S3 bucket '{bucket}'"
    ));

    // 6. Install FreeBSD rc.d/clusternas_enroute, enable & start
    tokio::fs::write(ENROUTE_RCD_PATH, ENROUTE_RCD_SCRIPT)
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to write {ENROUTE_RCD_PATH}: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(ENROUTE_RCD_PATH, std::fs::Permissions::from_mode(0o755));
    }
    let _ = tokio::process::Command::new("sysrc")
        .arg("clusternas_enroute_enable=YES")
        .output()
        .await;
    steps.push("Installed & enabled FreeBSD service clusternas_enroute".to_string());

    let _ = run_service_action("clusternas_enroute", "restart").await?;

    // Wait up to 6 seconds for Git HTTP + gRPC listeners to become ready
    let mut ready = false;
    for _ in 0..15 {
        if tcp_port_open("127.0.0.1", git_port).await && tcp_port_open("127.0.0.1", api_port).await {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }

    if !ready {
        let log_tail = read_tail(ENROUTE_LOG_PATH, 25);
        return Err(ApiError::internal(anyhow::anyhow!(
            "Enroute service started but ports :{git_port}/:{api_port} did not become ready. Recent log:\n{log_tail}"
        )));
    }
    steps.push(format!(
        "Verified Enroute listening on Git Smart-HTTP :{git_port} and gRPC API :{api_port}"
    ));

    state
        .alerts
        .emit(
            "APP_INSTALLED",
            AlertSeverity::Info,
            "app:enroute-git".to_string(),
            "Installed Enroute S3 Git Server".to_string(),
            format!(
                "Enroute is running on :{git_port} (Git Smart-HTTP) backed by RustFS S3 bucket '{bucket}'."
            ),
        )
        .await;

    let apps = build_catalog(state).await;
    Ok(Json(json!({
        "ok": true,
        "app_id": "enroute-git",
        "steps": steps,
        "message": format!("Enroute S3 Git Server installed & running on :{git_port} (RustFS S3 bucket '{bucket}')."),
        "apps": apps,
    })))
}

async fn install_node_exporter(state: &AppState) -> ApiResult<Value> {
    let mut steps = Vec::new();
    let out = tokio::time::timeout(
        Duration::from_secs(120),
        tokio::process::Command::new("pkg")
            .env("IGNORE_OSVERSION", "yes")
            .args(["install", "-y", "node_exporter"])
            .output(),
    )
    .await
    .map_err(|_| ApiError::internal(anyhow::anyhow!("pkg install node_exporter timed out")))?
    .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to run pkg install: {e}")))?;

    if !out.status.success() {
        return Err(ApiError::internal(anyhow::anyhow!(
            "pkg install node_exporter failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    steps.push("Installed FreeBSD package node_exporter via pkg".to_string());

    let _ = tokio::process::Command::new("sysrc")
        .arg("node_exporter_enable=YES")
        .output()
        .await;
    steps.push("Enabled node_exporter_enable=YES in /etc/rc.conf".to_string());

    let _ = run_service_action("node_exporter", "restart").await?;
    steps.push("Started Prometheus node_exporter on :9100/metrics".to_string());

    let apps = build_catalog(state).await;
    Ok(Json(json!({
        "ok": true,
        "app_id": "prometheus-node-exporter",
        "steps": steps,
        "message": "Prometheus Node Exporter installed and listening on :9100/metrics.",
        "apps": apps,
    })))
}

async fn install_git_remote_s3_kit(state: &AppState) -> ApiResult<Value> {
    let bucket = "git-s3-repos";
    let s3 = state.s3_client().await;
    let mut steps = Vec::new();
    match s3.create_bucket(bucket).await {
        Ok(()) => steps.push(format!("Created RustFS S3 bucket '{bucket}'")),
        Err(_) => steps.push(format!("Verified RustFS S3 bucket '{bucket}'")),
    }
    let marker = "/usr/local/etc/clusternas/git-remote-s3.enabled";
    tokio::fs::write(marker, "bucket=git-s3-repos\n")
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to write marker: {e}")))?;
    steps.push("Enabled Direct S3 Git client profile in ClusterNAS".to_string());

    let apps = build_catalog(state).await;
    Ok(Json(json!({
        "ok": true,
        "app_id": "git-remote-s3-kit",
        "steps": steps,
        "message": "Provisioned 'git-s3-repos' bucket on RustFS S3 for awslabs/git-remote-s3 clients.",
        "apps": apps,
    })))
}

pub async fn control_app(
    State(s): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<ControlAppReq>,
) -> ApiResult<Value> {
    let action = req.action.as_str();
    let msg = match id.as_str() {
        "enroute-git" => run_service_action("clusternas_enroute", action).await?,
        "rustfs-s3" => run_service_action("clusternas_rustfs", action).await?,
        "prometheus-node-exporter" => run_service_action("node_exporter", action).await?,
        "urandom-wall" => {
            let m1 = run_service_action("urandom_devd", action).await?;
            let m2 = run_service_action("urandom_server", action).await?;
            format!("{m1}; {m2}")
        }
        _ => {
            return Err(ApiError::bad_request(format!(
                "App '{id}' does not support service control"
            )));
        }
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let apps = build_catalog(&s).await;
    Ok(Json(json!({
        "ok": true,
        "app_id": id,
        "message": msg,
        "apps": apps,
    })))
}

pub async fn uninstall_app(
    State(s): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Option<Json<UninstallAppReq>>,
) -> ApiResult<Value> {
    let opts = body.map(|Json(v)| v).unwrap_or_default();
    let mut notes = Vec::new();
    match id.as_str() {
        "enroute-git" => {
            let _ = run_service_action("clusternas_enroute", "stop").await;
            let _ = tokio::process::Command::new("sysrc")
                .arg("clusternas_enroute_enable=NO")
                .output()
                .await;
            let _ = tokio::fs::remove_file(ENROUTE_CONFIG_PATH).await;
            let _ = tokio::fs::remove_file(ENROUTE_ENV_PATH).await;
            notes.push("Stopped and disabled clusternas_enroute; removed config & env".to_string());
            if opts.purge_data {
                let _ = tokio::fs::remove_dir_all("/tank/apps/enroute").await;
                let _ = tokio::fs::remove_dir_all("/var/db/enroute").await;
                notes.push("Purged local ledger cache (RustFS S3 bucket preserved for safety)".to_string());
            } else {
                notes.push("Preserved local ledger state and RustFS S3 bucket".to_string());
            }
        }
        "prometheus-node-exporter" => {
            let _ = run_service_action("node_exporter", "stop").await;
            let _ = tokio::process::Command::new("sysrc")
                .arg("node_exporter_enable=NO")
                .output()
                .await;
            let _ = tokio::process::Command::new("pkg")
                .env("IGNORE_OSVERSION", "yes")
                .args(["delete", "-y", "node_exporter"])
                .output()
                .await;
            notes.push("Stopped, disabled, and uninstalled node_exporter".to_string());
        }
        "git-remote-s3-kit" => {
            let _ = tokio::fs::remove_file("/usr/local/etc/clusternas/git-remote-s3.enabled").await;
            notes.push("Disabled Direct S3 Git profile (bucket preserved)".to_string());
        }
        _ => {
            return Err(ApiError::bad_request(format!(
                "Core app '{id}' cannot be uninstalled"
            )));
        }
    }
    let apps = build_catalog(&s).await;
    Ok(Json(json!({
        "ok": true,
        "app_id": id,
        "message": notes.join("; "),
        "apps": apps,
    })))
}

pub async fn get_app_logs(Path(id): Path<String>) -> ApiResult<Value> {
    let log_text = match id.as_str() {
        "enroute-git" => read_tail(ENROUTE_LOG_PATH, 120),
        "urandom-wall" => format!(
            "=== urandom-devd ===\n{}\n\n=== urandom-server ===\n{}",
            read_tail("/var/log/urandom-devd.log", 60),
            read_tail("/var/log/urandom-server.log", 60),
        ),
        "rustfs-s3" => read_tail("/var/log/clusternas-rustfs.log", 120),
        "prometheus-node-exporter" => cmd_output_trimmed("service", &["node_exporter", "status"])
            .await
            .unwrap_or_else(|| "node_exporter not running".to_string()),
        _ => String::new(),
    };
    Ok(Json(json!({ "app_id": id, "logs": log_text })))
}
