use anyhow::{Context, Result};
use clap::Parser;
use serde_json::Value;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

/// ClusterNAS MCP Stdio Bridge
///
/// Connects stdio-based AI agents (agy, Claude Code, Codex, OpenCode, Cursor)
/// to a running ClusterNAS daemon's Streamable HTTP MCP endpoint (`/mcp`).
#[derive(Debug, Parser)]
#[command(name = "clusternas-mcp", version, about)]
struct Cli {
    /// ClusterNAS MCP HTTP(S) endpoint URL
    #[arg(long, env = "CLUSTERNAS_MCP_URL", default_value = "https://127.0.0.1:8443/mcp")]
    url: String,

    /// Optional Bearer authentication token
    #[arg(long, env = "CLUSTERNAS_MCP_TOKEN")]
    token: Option<String>,

    /// Optional path to file containing Bearer token (chmod 0600)
    #[arg(long, env = "CLUSTERNAS_MCP_TOKEN_FILE")]
    token_file: Option<PathBuf>,

    /// Accept self-signed TLS certificates (typical for local NAS installs)
    #[arg(long, env = "CLUSTERNAS_MCP_INSECURE", default_value_t = false)]
    insecure: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let token = match (cli.token, cli.token_file) {
        (Some(t), _) if !t.trim().is_empty() => Some(t.trim().to_string()),
        (_, Some(path)) => {
            let content = std::fs::read_to_string(&path)
                .with_context(|| format!("reading token file {}", path.display()))?;
            let trimmed = content.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        _ => None,
    };

    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(cli.insecure)
        .build()
        .context("building HTTP client")?;

    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    let mut session_id: Option<String> = None;

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let payload: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                writeln!(stdout, "{}", err_resp)?;
                stdout.flush()?;
                continue;
            }
        };

        let mut req = client
            .post(&cli.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        if let Some(tok) = &token {
            req = req.bearer_auth(tok);
        }
        if let Some(sid) = &session_id {
            req = req.header("mcp-session-id", sid);
        }

        let resp = match req.json(&payload).send().await {
            Ok(r) => r,
            Err(e) => {
                if let Some(id) = payload.get("id").cloned() {
                    let err_resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32603, "message": format!("Transport error contacting {}: {e}", cli.url) }
                    });
                    writeln!(stdout, "{}", err_resp)?;
                    stdout.flush()?;
                }
                continue;
            }
        };

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            session_id = Some(sid.to_string());
        }

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.as_u16() == 202 || body.trim().is_empty() {
            continue;
        }
        writeln!(stdout, "{}", body.trim())?;
        stdout.flush()?;
    }

    Ok(())
}
