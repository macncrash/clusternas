mod agent;
mod api;
mod apps;
mod auth;
mod forge;
mod state;

use anyhow::{Context, Result};
use auth::mcp_security_middleware;
use axum::{
    http::{header, StatusCode, Uri},
    middleware,
    response::{IntoResponse, Response},
    Router,
};
use axum_server::tls_rustls::RustlsConfig;
use clap::Parser;
use clusternas_core::ClusterConfig;
use clusternas_mcp::{mcp_router, McpServer};
use clusternas_sys::{FreeBsdBackend, MockBackend, SystemBackend};
use clusternas_webdav::build_webdav_router;
use rust_embed::Embed;
use state::AppState;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing::{error, info, warn};

#[derive(Embed)]
#[folder = "../../ui/dist"]
struct UiAssets;

#[derive(Debug, Parser)]
#[command(
    name = "clusternas-server",
    version,
    about = "ClusterNAS — Agentic-first FreeBSD NAS Daemon (Captured Web UI + MCP + WebDAV)"
)]
struct Cli {
    /// Path to ClusterNAS TOML configuration file
    #[arg(long, env = "CLUSTERNAS_CONFIG", default_value = "/usr/local/etc/clusternas/config.toml")]
    config: PathBuf,

    /// Run with mock FreeBSD hardware backend (for local development / testing)
    #[arg(long, env = "CLUSTERNAS_MOCK", default_value_t = false)]
    mock: bool,

    /// Attempt to unlock hardware-token-encrypted ZFS volumes and exit (used by rc.d/clusternas_unlock)
    #[arg(long, default_value_t = false)]
    unlock_only: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "clusternas_server=info,clusternas_mcp=info,clusternas_webdav=info,tower_http=warn".into()),
        )
        .init();

    // Ensure ring CryptoProvider is installed for rustls 0.23
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cli = Cli::parse();
    let mut config = ClusterConfig::load(&cli.config)?;
    if config.alerts.is_empty() {
        config.alerts = clusternas_core::AlertRule::default_rules();
    }

    let sys: Arc<dyn SystemBackend> = if cli.mock {
        info!("Starting ClusterNAS in MOCK backend mode");
        Arc::new(MockBackend::new())
    } else {
        Arc::new(FreeBsdBackend::new())
    };

    let state = Arc::new(AppState::new(cli.config.clone(), config.clone(), sys));

    if cli.unlock_only {
        let unlocked = state.unlock_all_enrolled_volumes().await?;
        info!(?unlocked, "clusternas_unlock completed");
        return Ok(());
    }

    let mcp = Arc::new(McpServer::new(state.clone()));
    *state.mcp_server.write().await = Some(mcp.clone());

    // Ensure self-signed TLS certs exist
    if let Err(e) = ensure_tls_certs(
        &config.server.tls_cert_path,
        &config.server.tls_key_path,
        &config.node_name,
    ) {
        warn!(error = %e, "Could not auto-generate TLS certs; HTTPS listener may be skipped");
    }

    // Spawn background telemetry + alert evaluator loop
    let bg_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(10));
        loop {
            interval.tick().await;
            if let Ok(tel) = bg_state.sys.telemetry().await {
                let _ = bg_state.telemetry_tx.send(tel);
            }
            let cfg = bg_state.config.read().await.clone();
            let disks = bg_state.sys.list_disks().await.unwrap_or_default();
            let pools = bg_state.sys.list_pools().await.unwrap_or_default();
            let protos = bg_state.sys.protocol_status(&cfg).await;
            let token = bg_state.hardware_token_status().await;
            if let (Ok(protos), Ok(token)) = (protos, token) {
                bg_state
                    .alerts
                    .evaluate_snapshot(&cfg.alerts, &disks, &pools, &token, &protos)
                    .await;
            }
        }
    });

    // Spawn embedded WebDAV listener if enabled
    if config.webdav.enabled {
        let dav_cfg = state.webdav_config.clone();
        let dav_addr: SocketAddr = format!("{}:{}", config.webdav.bind_addr, config.webdav.port)
            .parse()
            .context("invalid webdav bind address")?;
        tokio::spawn(async move {
            let app = build_webdav_router(dav_cfg);
            info!("ClusterNAS WebDAV server listening on http://{dav_addr}");
            match tokio::net::TcpListener::bind(dav_addr).await {
                Ok(listener) => {
                    if let Err(e) = axum::serve(listener, app).await {
                        error!(error = %e, "WebDAV server stopped");
                    }
                }
                Err(e) => error!(error = %e, %dav_addr, "Failed to bind WebDAV listener"),
            }
        });
    }

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let protected_mcp = mcp_router(mcp).layer(middleware::from_fn_with_state(
        state.clone(),
        mcp_security_middleware,
    ));

    let app = Router::new()
        .merge(api::api_router(state.clone()))
        .merge(protected_mcp)
        .fallback(serve_embedded_ui)
        .layer(cors)
        .layer(TraceLayer::new_for_http());

    // Bind HTTP listener
    let http_addr: SocketAddr = format!("{}:{}", config.server.bind_addr, config.server.http_port)
        .parse()
        .context("invalid http bind address")?;
    let https_addr: SocketAddr =
        format!("{}:{}", config.server.bind_addr, config.server.https_port)
            .parse()
            .context("invalid https bind address")?;

    let http_app = app.clone();
    let http_task = tokio::spawn(async move {
        info!("ClusterNAS Web UI & API (HTTP) listening on http://{http_addr}");
        let listener = tokio::net::TcpListener::bind(http_addr).await?;
        axum::serve(
            listener,
            http_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await?;
        Ok::<(), anyhow::Error>(())
    });

    // Bind HTTPS listener if TLS certs exist
    let cert_path = config.server.tls_cert_path.clone();
    let key_path = config.server.tls_key_path.clone();
    if cert_path.exists() && key_path.exists() {
        let tls_cfg = RustlsConfig::from_pem_file(&cert_path, &key_path)
            .await
            .context("loading TLS certificate/key")?;
        info!("ClusterNAS Web UI & MCP (HTTPS) listening on https://{https_addr}");
        axum_server::bind_rustls(https_addr, tls_cfg)
            .serve(app.into_make_service_with_connect_info::<SocketAddr>())
            .await?;
    } else {
        warn!("TLS cert/key missing; serving HTTP only");
        http_task.await??;
    }

    Ok(())
}

async fn serve_embedded_ui(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if let Some(file) = UiAssets::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        return (
            [(header::CONTENT_TYPE, mime.as_ref())],
            file.data.into_owned(),
        )
            .into_response();
    }

    // SPA fallback to index.html for client-side routes
    if let Some(index) = UiAssets::get("index.html") {
        return (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            index.data.into_owned(),
        )
            .into_response();
    }

    (
        StatusCode::NOT_FOUND,
        "ClusterNAS UI assets not built. Run `cd ui && npm run build` before compiling.",
    )
        .into_response()
}

fn ensure_tls_certs(cert_path: &Path, key_path: &Path, hostname: &str) -> Result<()> {
    if cert_path.exists() && key_path.exists() {
        return Ok(());
    }
    if let Some(p) = cert_path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let sans = vec![
        hostname.to_string(),
        format!("{hostname}.local"),
        "localhost".to_string(),
        "127.0.0.1".to_string(),
    ];
    let certified = rcgen::generate_simple_self_signed(sans)?;
    std::fs::write(cert_path, certified.cert.pem())?;
    std::fs::write(key_path, certified.key_pair.serialize_pem())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(key_path, std::fs::Permissions::from_mode(0o600))?;
    }
    info!("Generated self-signed TLS certificate at {}", cert_path.display());
    Ok(())
}
