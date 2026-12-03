use crate::state::{extract_first_token_after, format_bytes_human, AppState};
use anyhow::{anyhow, Result};
use chrono::Utc;
use clusternas_core::{
    AgentChatRequest, AgentChatResponse, AgentToolTrace, CreateDatasetRequest, PendingAgentAction,
    UserRole,
};
use clusternas_mcp::McpDataProvider;
use serde_json::json;
use uuid::Uuid;

/// Built-in Agentic Console engine wired directly to ClusterNAS's MCP tools.
///
/// - Executes read-only telemetry/health/storage/S3/alert tools immediately.
/// - Gates mutating actions (`create_dataset`, `create_snapshot`, `trigger_scrub`, `create_s3_bucket`)
///   behind an explicit operator Approve/Reject confirmation token (`approve_action_id`).
pub async fn handle_agent_chat(
    state: &AppState,
    req: AgentChatRequest,
    role: UserRole,
) -> Result<AgentChatResponse> {
    let cfg = state.config.read().await.clone();
    let agent_used = req
        .agent
        .clone()
        .unwrap_or_else(|| cfg.agent.preferred_agent.clone());

    // 1. Check if operator is approving a pending mutating action
    if let Some(action_id) = &req.approve_action_id {
        if !role.can_write() {
            return Err(anyhow!(
                "Forbidden: Read-Only accounts cannot approve or execute mutating storage actions"
            ));
        }
        let pending = state
            .pending_actions
            .write()
            .await
            .remove(action_id)
            .ok_or_else(|| anyhow!("Pending action '{action_id}' not found or already executed"))?;

        return execute_approved_action(state, pending, &agent_used).await;
    }

    let msg = req.message.trim();
    let lower = msg.to_ascii_lowercase();
    let mut traces = Vec::new();

    let is_mutating_intent = lower.contains("create dataset")
        || lower.contains("new dataset")
        || lower.contains("create bucket")
        || lower.contains("new bucket")
        || (lower.contains("s3 bucket") && lower.contains("create"))
        || lower.contains("scrub")
        || (lower.contains("snapshot") && (lower.contains("create") || lower.contains("take")));

    if is_mutating_intent && !role.can_write() {
        return Ok(AgentChatResponse {
            reply: "Your account has the **Read-Only** role. You can inspect telemetry, SMART health, ZFS pools, S3 buckets, WebDAV shares, and alerts, but mutating actions require a **Read/Write** or **Admin** account.".into(),
            tool_calls: vec![],
            pending_approval: None,
            agent_used,
            timestamp: Utc::now(),
        });
    }

    // 2. Detect mutating intents and gate them behind approval when configured
    if lower.contains("create dataset") || lower.contains("new dataset") {
        let ds_name = extract_first_token_after(msg, &["dataset"])
            .unwrap_or("tank/ai-cache")
            .to_string();
        let compression = if lower.contains("zstd") {
            "zstd"
        } else {
            "lz4"
        };
        let pending = PendingAgentAction {
            id: Uuid::new_v4().to_string(),
            tool: "create_dataset".into(),
            description: format!(
                "Create ZFS dataset '{ds_name}' with compression={compression}"
            ),
            arguments: json!({
                "name": ds_name,
                "compression": compression,
                "encrypt_with_token": false
            }),
            risk: "MUTATING · ZFS".into(),
        };
        if cfg.agent.require_approval_for_mutations {
            state
                .pending_actions
                .write()
                .await
                .insert(pending.id.clone(), pending.clone());
            return Ok(AgentChatResponse {
                reply: format!(
                    "I prepared a ZFS dataset creation plan for `{ds_name}` (compression: `{compression}`). Please approve to execute via ClusterNAS MCP."
                ),
                tool_calls: traces,
                pending_approval: Some(pending),
                agent_used,
                timestamp: Utc::now(),
            });
        } else {
            return execute_approved_action(state, pending, &agent_used).await;
        }
    }

    if lower.contains("create bucket") || lower.contains("new bucket") || lower.contains("s3 bucket") && lower.contains("create") {
        let bucket = extract_first_token_after(msg, &["bucket"])
            .unwrap_or("clusternas-data")
            .to_ascii_lowercase();
        let pending = PendingAgentAction {
            id: Uuid::new_v4().to_string(),
            tool: "create_s3_bucket".into(),
            description: format!("Create RustFS S3 bucket '{bucket}'"),
            arguments: json!({ "name": bucket }),
            risk: "MUTATING · S3".into(),
        };
        if cfg.agent.require_approval_for_mutations {
            state
                .pending_actions
                .write()
                .await
                .insert(pending.id.clone(), pending.clone());
            return Ok(AgentChatResponse {
                reply: format!(
                    "Ready to create RustFS S3 bucket `{bucket}`. Click Approve to execute."
                ),
                tool_calls: traces,
                pending_approval: Some(pending),
                agent_used,
                timestamp: Utc::now(),
            });
        } else {
            return execute_approved_action(state, pending, &agent_used).await;
        }
    }

    if lower.contains("scrub") {
        let pool = extract_first_token_after(msg, &["on", "pool", "scrub"])
            .unwrap_or("tank")
            .to_string();
        let pending = PendingAgentAction {
            id: Uuid::new_v4().to_string(),
            tool: "trigger_scrub".into(),
            description: format!("Start an online ZFS scrub on pool '{pool}'"),
            arguments: json!({ "pool": pool }),
            risk: "MUTATING · I/O".into(),
        };
        if cfg.agent.require_approval_for_mutations {
            state
                .pending_actions
                .write()
                .await
                .insert(pending.id.clone(), pending.clone());
            return Ok(AgentChatResponse {
                reply: format!(
                    "Prepared online ZFS scrub for pool `{pool}`. Approve to begin background data verification."
                ),
                tool_calls: traces,
                pending_approval: Some(pending),
                agent_used,
                timestamp: Utc::now(),
            });
        } else {
            return execute_approved_action(state, pending, &agent_used).await;
        }
    }

    if lower.contains("snapshot") && (lower.contains("create") || lower.contains("take")) {
        let dataset = extract_first_token_after(msg, &["of", "on", "dataset", "snapshot"])
            .unwrap_or("tank/s3")
            .to_string();
        let snap_name = format!("agent-{}", Utc::now().format("%Y%m%d-%H%M%S"));
        let pending = PendingAgentAction {
            id: Uuid::new_v4().to_string(),
            tool: "create_snapshot".into(),
            description: format!("Create ZFS snapshot '{dataset}@{snap_name}'"),
            arguments: json!({ "dataset": dataset, "snap_name": snap_name }),
            risk: "MUTATING · ZFS".into(),
        };
        state
            .pending_actions
            .write()
            .await
            .insert(pending.id.clone(), pending.clone());
        return Ok(AgentChatResponse {
            reply: format!("Prepared snapshot `{dataset}@{snap_name}`. Click Approve to create."),
            tool_calls: traces,
            pending_approval: Some(pending),
            agent_used,
            timestamp: Utc::now(),
        });
    }

    // 3. Read-only MCP tool orchestration
    let mut sections = Vec::new();

    if lower.contains("smart") || lower.contains("disk") || lower.contains("drive") || lower.contains("temp") {
        let disks = state.list_disks().await?;
        let healthy = disks
            .iter()
            .filter(|d| d.smart.as_ref().map(|s| s.passed).unwrap_or(true))
            .count();
        let max_temp = disks
            .iter()
            .filter_map(|d| d.smart.as_ref().and_then(|s| s.temperature_c))
            .max();
        traces.push(AgentToolTrace {
            tool: "list_disks".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("{} drives scanned ({} SMART PASSED)", disks.len(), healthy),
        });
        let mut lines = vec![format!(
            "Drive Inventory & SMART Health ({} drives, {} healthy, peak temp: {}):",
            disks.len(),
            healthy,
            max_temp.map(|t| format!("{t}°C")).unwrap_or_else(|| "N/A".into())
        )];
        for d in &disks {
            let temp = d
                .smart
                .as_ref()
                .and_then(|s| s.temperature_c)
                .map(|t| format!("{t}°C"))
                .unwrap_or_else(|| "-".into());
            let health = d
                .smart
                .as_ref()
                .map(|s| if s.passed { "PASSED" } else { "FAILED" })
                .unwrap_or("N/A");
            lines.push(format!(
                "• {} ({}) — {} · {} · SMART {} · Temp {}",
                d.device,
                d.descr,
                format_bytes_human(d.mediasize_bytes),
                d.pool.as_deref().unwrap_or("available"),
                health,
                temp
            ));
        }
        sections.push(lines.join("\n"));
    }

    if lower.contains("pool") || lower.contains("zfs") || lower.contains("capacity") || lower.contains("storage") || lower.contains("encrypt") {
        let pools = state.list_pools().await?;
        traces.push(AgentToolTrace {
            tool: "list_pools".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("{} ZFS pools inspected", pools.len()),
        });
        let mut lines = vec![format!("ZFS Pools ({}):", pools.len())];
        for p in &pools {
            lines.push(format!(
                "• {} [{}] — {} total / {} used ({}%) · {} datasets · Encryption: {}",
                p.name,
                p.health,
                format_bytes_human(p.size_bytes),
                format_bytes_human(p.alloc_bytes),
                p.cap_pct,
                p.datasets.len(),
                if p.encrypted {
                    format!("AES-256-GCM ({})", p.key_status.as_deref().unwrap_or("available"))
                } else {
                    "unencrypted".into()
                }
            ));
        }
        sections.push(lines.join("\n"));
    }

    if lower.contains("bucket") || lower.contains("s3") || lower.contains("rustfs") || lower.contains("webdav") || lower.contains("share") {
        let buckets = state.list_s3_buckets().await.unwrap_or_default();
        let shares = state.list_webdav_shares().await.unwrap_or_default();
        traces.push(AgentToolTrace {
            tool: "list_s3_buckets".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("{} RustFS buckets", buckets.len()),
        });
        traces.push(AgentToolTrace {
            tool: "list_webdav_shares".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("{} WebDAV shares", shares.len()),
        });
        let b_list = if buckets.is_empty() {
            "none".into()
        } else {
            buckets
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let w_list = if shares.is_empty() {
            "none".into()
        } else {
            shares
                .iter()
                .map(|s| format!("{} ({})", s.name, s.url_path))
                .collect::<Vec<_>>()
                .join(", ")
        };
        sections.push(format!(
            "Sharing Summary:\n• RustFS S3 Buckets ({}): {}\n• WebDAV Shares ({}): {}",
            buckets.len(),
            b_list,
            shares.len(),
            w_list
        ));
    }

    if lower.contains("alert") || lower.contains("protocol") || lower.contains("security") || lower.contains("token") || lower.contains("tpm") {
        let alerts = state.list_alerts().await?;
        let protos = state.protocol_status().await?;
        let token = state.token_status().await?;
        let unack = alerts.iter().filter(|a| !a.acknowledged).count();
        traces.push(AgentToolTrace {
            tool: "list_alerts".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("{unack} unacknowledged alerts"),
        });
        traces.push(AgentToolTrace {
            tool: "get_hardware_token_status".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("TPM2={}, USB tokens={}", token.tpm2_present, token.usb_tokens.len()),
        });
        sections.push(format!(
            "Security & Alerts:\n• Active Unacknowledged Alerts: {}\n• Protocols: RustFS={}, WebDAV={}, SMB={}, NFS={}\n• Hardware Vault: backend={:?}, TPM2={}, USB tokens={}, Enrolled volumes={}",
            unack,
            if protos.rustfs.running { "RUNNING" } else { "STOPPED" },
            if protos.webdav.running { "RUNNING" } else { "STOPPED" },
            if protos.smb_disabled { "DISABLED" } else { "ACTIVE" },
            if protos.nfs_disabled { "DISABLED" } else { "ACTIVE" },
            token.active_vault_backend,
            if token.tpm2_present { "PRESENT" } else { "ABSENT" },
            token.usb_tokens.len(),
            token.enrolled_volumes.len()
        ));
    }

    // Default full system summary if no specific keyword matched
    if sections.is_empty() {
        let tel = state.telemetry().await?;
        let pools = state.list_pools().await?;
        let alerts = state.list_alerts().await?;
        traces.push(AgentToolTrace {
            tool: "get_system_telemetry".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("{} · {} cores", tel.hostname, tel.cpu_cores),
        });
        traces.push(AgentToolTrace {
            tool: "list_pools".into(),
            arguments: json!({}),
            status: "ok".into(),
            summary: format!("{} ZFS pools", pools.len()),
        });
        sections.push(format!(
            "ClusterNAS Node `{}` ({}):\n• CPU: {} ({} cores, {:.1}% busy)\n• RAM: {} / {} (ZFS ARC: {})\n• Pools: {} ({})\n• Active Alerts: {}\n\nTip: Try asking to inspect SMART drives, summarize encryption & key vault, list S3 buckets, create a dataset, or trigger a scrub.",
            tel.hostname,
            tel.os_version,
            tel.cpu_model,
            tel.cpu_cores,
            tel.cpu_usage_pct,
            format_bytes_human(tel.mem_used_bytes),
            format_bytes_human(tel.mem_total_bytes),
            format_bytes_human(tel.mem_arc_bytes),
            pools.len(),
            pools.iter().map(|p| format!("{} [{}]", p.name, p.health)).collect::<Vec<_>>().join(", "),
            alerts.iter().filter(|a| !a.acknowledged).count()
        ));
    }

    Ok(AgentChatResponse {
        reply: sections.join("\n\n"),
        tool_calls: traces,
        pending_approval: None,
        agent_used,
        timestamp: Utc::now(),
    })
}

async fn execute_approved_action(
    state: &AppState,
    action: PendingAgentAction,
    agent_used: &str,
) -> Result<AgentChatResponse> {
    let mut traces = Vec::new();
    let reply = match action.tool.as_str() {
        "create_dataset" => {
            let name = action.arguments["name"]
                .as_str()
                .ok_or_else(|| anyhow!("missing dataset name"))?
                .to_string();
            let compression = action.arguments["compression"].as_str().map(String::from);
            let encrypt_with_token = action.arguments["encrypt_with_token"]
                .as_bool()
                .unwrap_or(false);
            let ds = state
                .create_dataset(CreateDatasetRequest {
                    name: name.clone(),
                    compression,
                    quota: None,
                    recordsize: None,
                    mountpoint: None,
                    encrypt_with_token,
                })
                .await?;
            traces.push(AgentToolTrace {
                tool: "create_dataset".into(),
                arguments: action.arguments,
                status: "ok".into(),
                summary: format!("Mounted at {}", ds.mountpoint),
            });
            format!(
                "Created ZFS dataset `{}` mounted at `{}` (compression: {}, encryption: {}).",
                ds.name, ds.mountpoint, ds.compression, ds.encryption
            )
        }
        "create_s3_bucket" => {
            let name = action.arguments["name"]
                .as_str()
                .ok_or_else(|| anyhow!("missing bucket name"))?
                .to_string();
            state.create_s3_bucket(&name).await?;
            traces.push(AgentToolTrace {
                tool: "create_s3_bucket".into(),
                arguments: action.arguments,
                status: "ok".into(),
                summary: format!("Bucket '{name}' created"),
            });
            format!("Created RustFS S3 bucket `{name}`.")
        }
        "trigger_scrub" => {
            let pool = action.arguments["pool"]
                .as_str()
                .ok_or_else(|| anyhow!("missing pool name"))?;
            let msg = state.trigger_scrub(pool).await?;
            traces.push(AgentToolTrace {
                tool: "trigger_scrub".into(),
                arguments: action.arguments,
                status: "ok".into(),
                summary: msg.clone(),
            });
            msg
        }
        "create_snapshot" => {
            let dataset = action.arguments["dataset"]
                .as_str()
                .ok_or_else(|| anyhow!("missing dataset"))?;
            let snap_name = action.arguments["snap_name"]
                .as_str()
                .ok_or_else(|| anyhow!("missing snap_name"))?;
            let snap = state.create_snapshot(dataset, snap_name).await?;
            traces.push(AgentToolTrace {
                tool: "create_snapshot".into(),
                arguments: action.arguments,
                status: "ok".into(),
                summary: snap.full_name.clone(),
            });
            format!("Created ZFS snapshot `{}`.", snap.full_name)
        }
        other => return Err(anyhow!("Unsupported agent action: {other}")),
    };

    Ok(AgentChatResponse {
        reply,
        tool_calls: traces,
        pending_approval: None,
        agent_used: agent_used.to_string(),
        timestamp: Utc::now(),
    })
}
