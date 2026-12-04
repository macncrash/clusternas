use crate::api::{ApiError, ApiResult};
use crate::apps::{
    enroute_configured_bucket, enroute_configured_ports, tcp_port_open, ENROUTE_BIN,
};
use crate::auth::AuthContext;
use crate::state::AppState;
use axum::extract::{Extension, Query, State};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const FORGE_META_PATH: &str = "/var/db/clusternas/forge-meta.json";
const FORGE_CACHE_ROOT: &str = "/var/db/clusternas/forge-cache";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ForgeRepoMeta {
    description: String,
    created_by: String,
    created_at: String,
}

type ForgeMetaStore = BTreeMap<String, ForgeRepoMeta>;

fn load_meta() -> ForgeMetaStore {
    std::fs::read_to_string(FORGE_META_PATH)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_meta(store: &ForgeMetaStore) {
    if let Some(parent) = FsPath::new(FORGE_META_PATH).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(store) {
        let _ = std::fs::write(FORGE_META_PATH, raw);
    }
}

pub fn validate_repo_key(raw: &str) -> Result<String, ApiError> {
    let key = raw.trim().trim_end_matches(".git").trim_matches('/');
    if key.is_empty() || key.len() > 120 {
        return Err(ApiError::bad_request(
            "Repository name must be 1–120 characters (e.g. 'my-app' or 'team/my-app')",
        ));
    }
    if key.contains("..") || key.contains("//") || key.starts_with('-') {
        return Err(ApiError::bad_request(
            "Repository name cannot contain '..', '//', or start with '-'",
        ));
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        return Err(ApiError::bad_request(
            "Repository name may only contain letters, digits, '.', '_', '-', and '/'",
        ));
    }
    Ok(key.to_string())
}

fn validate_rel_path(raw: &str, allow_empty: bool) -> Result<String, ApiError> {
    let clean = raw.trim().trim_matches('/');
    if clean.is_empty() {
        return if allow_empty {
            Ok(String::new())
        } else {
            Err(ApiError::bad_request("File path is required"))
        };
    }
    if clean.contains("..") || clean.contains('\0') || clean.starts_with('/') {
        return Err(ApiError::bad_request("Invalid repository path"));
    }
    Ok(clean.to_string())
}

fn validate_git_ref(raw: &str) -> Result<String, ApiError> {
    let r = raw.trim();
    if r.is_empty() || r.len() > 128 || r.starts_with('-') || r.contains("..") || r.contains(' ') {
        return Err(ApiError::bad_request("Invalid git branch or ref name"));
    }
    if !r
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        return Err(ApiError::bad_request("Invalid characters in git ref"));
    }
    Ok(r.to_string())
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

async fn run_enroute_json(args: &[&str]) -> Result<Value, ApiError> {
    if !FsPath::new(ENROUTE_BIN).exists() {
        return Err(ApiError::bad_request(
            "Enroute S3 Git Server is not installed. Install it in one click from the App Store tab.",
        ));
    }
    let (_, api_port) = enroute_configured_ports();
    let api_url = format!("http://127.0.0.1:{api_port}");
    let out = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::process::Command::new(ENROUTE_BIN)
            .args(args)
            .args(["--api", &api_url, "--json"])
            .output(),
    )
    .await
    .map_err(|_| ApiError::internal(anyhow::anyhow!("enroute CLI timed out")))?
    .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to run enroute: {e}")))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(ApiError::internal(anyhow::anyhow!(
            "Enroute error: {detail}"
        )));
    }
    let parsed: Value = serde_json::from_slice(&out.stdout).map_err(|e| {
        ApiError::internal(anyhow::anyhow!(
            "Invalid JSON from enroute ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        ))
    })?;
    Ok(parsed)
}

fn cache_dir_for(repo_key: &str) -> PathBuf {
    let hash = hex::encode(Sha256::digest(repo_key.as_bytes()));
    PathBuf::from(FORGE_CACHE_ROOT).join(format!("{}.git", &hash[..24]))
}

/// Sync a lightweight local bare git mirror of `repo_key` from loopback Enroute Smart-HTTP
/// so we can browse trees, commits, diffs, and READMEs instantaneously.
async fn sync_repo_cache(repo_key: &str) -> Result<PathBuf, ApiError> {
    let (git_port, _) = enroute_configured_ports();
    let remote_url = format!("http://127.0.0.1:{git_port}/{repo_key}.git");
    let dir = cache_dir_for(repo_key);
    tokio::fs::create_dir_all(FORGE_CACHE_ROOT)
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to create forge cache dir: {e}")))?;

    if !dir.join("HEAD").exists() {
        let _ = tokio::fs::remove_dir_all(&dir).await;
        let out = tokio::time::timeout(
            Duration::from_secs(20),
            tokio::process::Command::new("git")
                .args(["init", "--bare", "--quiet"])
                .arg(&dir)
                .output(),
        )
        .await
        .map_err(|_| ApiError::internal(anyhow::anyhow!("git init --bare timed out")))?
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to run git init: {e}")))?;
        if !out.status.success() {
            return Err(ApiError::internal(anyhow::anyhow!(
                "git init failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )));
        }
    }

    // Fetch all heads and tags from local Enroute into the bare cache
    let _ = tokio::time::timeout(
        Duration::from_secs(25),
        tokio::process::Command::new("git")
            .arg("--git-dir")
            .arg(&dir)
            .args([
                "fetch",
                "--prune",
                "--quiet",
                &remote_url,
                "+refs/heads/*:refs/heads/*",
                "+refs/tags/*:refs/tags/*",
            ])
            .output(),
    )
    .await;

    Ok(dir)
}

async fn run_git(dir: &FsPath, args: &[&str]) -> Option<Vec<u8>> {
    let out = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new("git")
            .arg("--git-dir")
            .arg(dir)
            .args(args)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if out.status.success() {
        Some(out.stdout)
    } else {
        None
    }
}

pub async fn get_forge_status(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let nas_host = primary_nas_host(&s).await;
    let (git_port, api_port) = enroute_configured_ports();
    let bucket = enroute_configured_bucket();
    let installed = FsPath::new(ENROUTE_BIN).exists();
    let running =
        tcp_port_open("127.0.0.1", git_port).await && tcp_port_open("127.0.0.1", api_port).await;

    let repo_count = if running {
        run_enroute_json(&["repo", "list"])
            .await
            .ok()
            .and_then(|v| v.as_array().map(|a| a.len()))
            .unwrap_or(0)
    } else {
        0
    };

    // Inspect live RustFS S3 bucket stats for the Enroute bucket
    let (s3_object_count, s3_total_bytes) =
        match s.s3_client().await.list_objects(&bucket, None).await {
        Ok(objs) => {
            let total: u64 = objs.iter().map(|o| o.size_bytes).sum();
            (objs.len(), total)
        }
        Err(_) => (0, 0),
    };

    Ok(Json(json!({
        "installed": installed,
        "running": running,
        "git_port": git_port,
        "api_port": api_port,
        "git_base_url": format!("http://{nas_host}:{git_port}"),
        "s3_bucket": bucket,
        "s3_object_count": s3_object_count,
        "s3_total_bytes": s3_total_bytes,
        "repo_count": repo_count,
    })))
}

pub async fn list_forge_repos(State(s): State<Arc<AppState>>) -> ApiResult<Value> {
    let nas_host = primary_nas_host(&s).await;
    let (git_port, api_port) = enroute_configured_ports();
    if !tcp_port_open("127.0.0.1", api_port).await {
        return Ok(Json(json!({ "running": false, "repos": [] })));
    }

    let raw = run_enroute_json(&["repo", "list"]).await?;
    let meta = load_meta();
    let mut repos = Vec::new();
    if let Some(arr) = raw.as_array() {
        for item in arr {
            let key = item
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if key.is_empty() {
                continue;
            }
            let default_branch_raw = item
                .get("default_branch")
                .and_then(Value::as_str)
                .unwrap_or("refs/heads/main");
            let default_branch = default_branch_raw
                .strip_prefix("refs/heads/")
                .unwrap_or(default_branch_raw)
                .to_string();
            let m = meta.get(&key);
            repos.push(json!({
                "key": key,
                "default_branch": default_branch,
                "object_format": item.get("object_format").and_then(Value::as_str).unwrap_or("sha1"),
                "last_push": item.get("last_push").cloned().unwrap_or(Value::Null),
                "description": m.map(|x| x.description.clone()).unwrap_or_default(),
                "created_by": m.map(|x| x.created_by.clone()).unwrap_or_default(),
                "clone_url": format!("http://{nas_host}:{git_port}/{key}.git"),
            }));
        }
    }
    repos.sort_by(|a, b| {
        let ka = a.get("key").and_then(Value::as_str).unwrap_or("");
        let kb = b.get("key").and_then(Value::as_str).unwrap_or("");
        ka.cmp(kb)
    });

    Ok(Json(json!({ "running": true, "repos": repos })))
}

#[derive(Deserialize)]
pub struct CreateRepoReq {
    pub key: String,
    pub description: Option<String>,
    pub default_branch: Option<String>,
    pub init_readme: Option<bool>,
}

pub async fn create_forge_repo(
    State(s): State<Arc<AppState>>,
    ctx: Option<Extension<AuthContext>>,
    Json(req): Json<CreateRepoReq>,
) -> ApiResult<Value> {
    let key = validate_repo_key(&req.key)?;
    let branch = validate_git_ref(req.default_branch.as_deref().unwrap_or("main"))?;
    let branch_short = branch.strip_prefix("refs/heads/").unwrap_or(&branch).to_string();
    let default_ref = format!("refs/heads/{branch_short}");
    let description = req.description.unwrap_or_default().trim().to_string();
    let init_readme = req.init_readme.unwrap_or(true);

    let created = run_enroute_json(&[
        "repo",
        "create",
        &key,
        "--default-branch",
        &default_ref,
    ])
    .await?;

    let author_name = ctx
        .as_ref()
        .map(|Extension(c)| c.username.clone())
        .unwrap_or_else(|| "clusternas".to_string());
    let node_name = s.config.read().await.node_name.clone();

    if init_readme {
        let readme_body = if description.is_empty() {
            format!(
                "# {key}\n\nHosted on **ClusterNAS Git Forge** (Enroute + RustFS S3).\n"
            )
        } else {
            format!(
                "# {key}\n\n{description}\n\nHosted on **ClusterNAS Git Forge** (Enroute + RustFS S3).\n"
            )
        };
        let tmp_path = format!(
            "/tmp/cnas-readme-{}-{}.md",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        tokio::fs::write(&tmp_path, &readme_body)
            .await
            .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to stage README: {e}")))?;

        let author = format!("{author_name} <{author_name}@{node_name}.local>");
        let put_arg = format!("README.md=@{tmp_path}");
        let commit_res = run_enroute_json(&[
            "commit",
            &key,
            "--branch",
            &branch_short,
            "-m",
            "Initial commit (README.md)",
            "--author",
            &author,
            "--put",
            &put_arg,
        ])
        .await;
        let _ = tokio::fs::remove_file(&tmp_path).await;
        if commit_res.is_err() {
            tracing::warn!(repo = %key, "Initial README commit skipped/failed");
        }
    }

    let mut meta = load_meta();
    meta.insert(
        key.clone(),
        ForgeRepoMeta {
            description,
            created_by: author_name,
            created_at: Utc::now().to_rfc3339(),
        },
    );
    save_meta(&meta);

    let nas_host = primary_nas_host(&s).await;
    let (git_port, _) = enroute_configured_ports();

    Ok(Json(json!({
        "ok": true,
        "key": key,
        "default_branch": branch_short,
        "clone_url": format!("http://{nas_host}:{git_port}/{key}.git"),
        "enroute": created,
    })))
}

#[derive(Deserialize)]
pub struct RepoQuery {
    pub repo: String,
    #[serde(rename = "ref")]
    pub git_ref: Option<String>,
    pub path: Option<String>,
}

pub async fn delete_forge_repo(Query(q): Query<RepoQuery>) -> ApiResult<Value> {
    let key = validate_repo_key(&q.repo)?;
    let _ = run_enroute_json(&["repo", "delete", &key]).await?;
    let mut meta = load_meta();
    meta.remove(&key);
    save_meta(&meta);
    let _ = tokio::fs::remove_dir_all(cache_dir_for(&key)).await;
    Ok(Json(json!({ "ok": true, "deleted": key })))
}

#[derive(Serialize)]
struct TreeEntry {
    name: String,
    path: String,
    kind: String, // "tree" | "blob"
    mode: String,
    oid: String,
    size: Option<u64>,
}

#[derive(Serialize)]
struct CommitSummary {
    sha: String,
    short_sha: String,
    author: String,
    email: String,
    date: String,
    subject: String,
}

pub async fn get_repo_overview(
    State(s): State<Arc<AppState>>,
    Query(q): Query<RepoQuery>,
) -> ApiResult<Value> {
    let key = validate_repo_key(&q.repo)?;
    let subpath = validate_rel_path(q.path.as_deref().unwrap_or(""), true)?;

    let repo_info = run_enroute_json(&["repo", "get", &key]).await?;
    let refs_val = run_enroute_json(&["refs", &key]).await.unwrap_or_else(|_| json!([]));

    let mut branches = Vec::new();
    let mut tags = Vec::new();
    let refs_arr = refs_val
        .get("refs")
        .and_then(Value::as_array)
        .or_else(|| refs_val.as_array());
    if let Some(arr) = refs_arr {
        for item in arr {
            let name = item.get("name").and_then(Value::as_str).unwrap_or("");
            if let Some(b) = name.strip_prefix("refs/heads/") {
                branches.push(b.to_string());
            } else if let Some(t) = name.strip_prefix("refs/tags/") {
                tags.push(t.to_string());
            }
        }
    }
    branches.sort();
    tags.sort();

    let default_branch = repo_info
        .get("default_branch")
        .and_then(Value::as_str)
        .unwrap_or("refs/heads/main")
        .strip_prefix("refs/heads/")
        .unwrap_or("main")
        .to_string();

    let active_ref = match q.git_ref.as_deref() {
        Some(r) if !r.trim().is_empty() => validate_git_ref(r)?,
        _ => {
            if branches.contains(&default_branch) {
                default_branch.clone()
            } else {
                branches.first().cloned().unwrap_or_else(|| default_branch.clone())
            }
        }
    };

    let mut tree_entries = Vec::new();
    let mut commits = Vec::new();
    let mut readme: Option<String> = None;

    if !branches.is_empty() || !tags.is_empty() {
        let dir = sync_repo_cache(&key).await?;
        let spec = if subpath.is_empty() {
            active_ref.clone()
        } else {
            format!("{active_ref}:{subpath}")
        };

        // 1. Directory tree (`git ls-tree -l <ref>[:<subpath>]`)
        if let Some(raw_tree) = run_git(&dir, &["ls-tree", "-l", &spec]).await {
            let text = String::from_utf8_lossy(&raw_tree);
            for line in text.lines() {
                let Some((meta_part, name)) = line.split_once('\t') else {
                    continue;
                };
                let cols: Vec<&str> = meta_part.split_whitespace().collect();
                if cols.len() < 4 {
                    continue;
                }
                let mode = cols[0].to_string();
                let kind = cols[1].to_string();
                let oid = cols[2].to_string();
                let size = cols[3].parse::<u64>().ok();
                let full_path = if subpath.is_empty() {
                    name.to_string()
                } else {
                    format!("{subpath}/{name}")
                };
                tree_entries.push(TreeEntry {
                    name: name.to_string(),
                    path: full_path,
                    kind,
                    mode,
                    oid,
                    size,
                });
            }
            // Directories first, then files alphabetically (GitHub style)
            tree_entries.sort_by(|a, b| {
                let ord_kind = (a.kind != "tree").cmp(&(b.kind != "tree"));
                ord_kind.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }

        // 2. Recent commits (`git log -n 25`)
        let log_fmt = "%H%x1f%h%x1f%an%x1f%ae%x1f%aI%x1f%s";
        if let Some(raw_log) = run_git(&dir, &["log", "-n", "25", &format!("--format={log_fmt}"), &active_ref]).await {
            let text = String::from_utf8_lossy(&raw_log);
            for line in text.lines() {
                let cols: Vec<&str> = line.split('\x1f').collect();
                if cols.len() >= 6 {
                    commits.push(CommitSummary {
                        sha: cols[0].to_string(),
                        short_sha: cols[1].to_string(),
                        author: cols[2].to_string(),
                        email: cols[3].to_string(),
                        date: cols[4].to_string(),
                        subject: cols[5].to_string(),
                    });
                }
            }
        }

        // 3. Auto-load README.md in current directory if present
        if let Some(readme_entry) = tree_entries.iter().find(|e| {
            e.kind == "blob"
                && matches!(
                    e.name.to_ascii_lowercase().as_str(),
                    "readme.md" | "readme.txt" | "readme"
                )
        }) {
            let blob_spec = format!("{active_ref}:{}", readme_entry.path);
            if let Some(bytes) = run_git(&dir, &["show", &blob_spec]).await {
                if bytes.len() <= 256 * 1024 {
                    if let Ok(text) = String::from_utf8(bytes) {
                        readme = Some(text);
                    }
                }
            }
        }
    }

    let meta = load_meta();
    let nas_host = primary_nas_host(&s).await;
    let (git_port, _) = enroute_configured_ports();

    Ok(Json(json!({
        "key": key,
        "description": meta.get(&key).map(|m| m.description.clone()).unwrap_or_default(),
        "default_branch": default_branch,
        "active_ref": active_ref,
        "path": subpath,
        "clone_url": format!("http://{nas_host}:{git_port}/{key}.git"),
        "branches": branches,
        "tags": tags,
        "tree": tree_entries,
        "commits": commits,
        "readme": readme,
        "is_empty": branches.is_empty(),
    })))
}

pub async fn get_repo_blob(Query(q): Query<RepoQuery>) -> ApiResult<Value> {
    let key = validate_repo_key(&q.repo)?;
    let path = validate_rel_path(q.path.as_deref().unwrap_or(""), false)?;
    let git_ref = validate_git_ref(q.git_ref.as_deref().unwrap_or("main"))?;

    let dir = sync_repo_cache(&key).await?;
    let spec = format!("{git_ref}:{path}");
    let bytes = run_git(&dir, &["show", &spec]).await.ok_or_else(|| {
        ApiError::bad_request(format!("File '{path}' not found at ref '{git_ref}'"))
    })?;

    let size = bytes.len();
    let max_preview = 512 * 1024;
    let is_binary = bytes.iter().take(4096).any(|&b| b == 0);
    if is_binary || size > max_preview {
        return Ok(Json(json!({
            "repo": key,
            "ref": git_ref,
            "path": path,
            "size": size,
            "is_binary": is_binary,
            "truncated": size > max_preview,
            "content": Value::Null,
        })));
    }

    let content = String::from_utf8_lossy(&bytes).to_string();
    Ok(Json(json!({
        "repo": key,
        "ref": git_ref,
        "path": path,
        "size": size,
        "is_binary": false,
        "truncated": false,
        "content": content,
    })))
}

#[derive(Deserialize)]
pub struct WebCommitReq {
    pub repo: String,
    pub branch: String,
    pub path: String,
    pub content: String,
    pub message: String,
    pub author: Option<String>,
}

pub async fn commit_repo_file(
    State(s): State<Arc<AppState>>,
    ctx: Option<Extension<AuthContext>>,
    Json(req): Json<WebCommitReq>,
) -> ApiResult<Value> {
    let key = validate_repo_key(&req.repo)?;
    let branch = validate_git_ref(&req.branch)?;
    let branch_short = branch.strip_prefix("refs/heads/").unwrap_or(&branch).to_string();
    let rel_path = validate_rel_path(&req.path, false)?;
    let msg = req.message.trim();
    if msg.is_empty() {
        return Err(ApiError::bad_request("Commit message is required"));
    }

    let author_name = ctx
        .as_ref()
        .map(|Extension(c)| c.username.clone())
        .unwrap_or_else(|| "clusternas".to_string());
    let node_name = s.config.read().await.node_name.clone();
    let author = req
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("{author_name} <{author_name}@{node_name}.local>"));

    let tmp_path = format!(
        "/tmp/cnas-commit-{}-{}.blob",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    tokio::fs::write(&tmp_path, req.content.as_bytes())
        .await
        .map_err(|e| ApiError::internal(anyhow::anyhow!("Failed to stage commit file: {e}")))?;

    let put_arg = format!("{rel_path}=@{tmp_path}");
    let res = run_enroute_json(&[
        "commit",
        &key,
        "--branch",
        &branch_short,
        "-m",
        msg,
        "--author",
        &author,
        "--put",
        &put_arg,
    ])
    .await;
    let _ = tokio::fs::remove_file(&tmp_path).await;
    let committed = res?;

    Ok(Json(json!({
        "ok": true,
        "repo": key,
        "branch": branch_short,
        "path": rel_path,
        "commit": committed,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_key_validation_accepts_namespaced_and_rejects_traversal() {
        assert_eq!(validate_repo_key("hello.git").unwrap(), "hello");
        assert_eq!(validate_repo_key("acme/widgets-v2").unwrap(), "acme/widgets-v2");
        assert!(validate_repo_key("../etc/passwd").is_err());
        assert!(validate_repo_key("-bad").is_err());
        assert!(validate_repo_key("bad space").is_err());
        assert!(validate_repo_key("").is_err());
    }
}
