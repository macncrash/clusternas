use crate::alerts::AlertRule;
use crate::auth::AccessControlConfig;
use crate::models::{VaultBackend, WebDavShare};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterConfig {
    pub schema_version: u32,
    pub node_name: String,
    pub server: ServerConfig,
    pub rustfs: RustFsConfig,
    pub webdav: WebDavConfig,
    pub afs: AfsConfig,
    pub keyvault: KeyVaultConfig,
    pub agent: AgentConfig,
    #[serde(default)]
    pub access: AccessControlConfig,
    pub alerts: Vec<AlertRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub bind_addr: String,
    pub http_port: u16,
    pub https_port: u16,
    pub tls_cert_path: PathBuf,
    pub tls_key_path: PathBuf,
    pub data_dir: PathBuf,
    pub api_token_hash: Option<String>,
    pub admin_user: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RustFsConfig {
    pub enabled: bool,
    pub binary_path: PathBuf,
    pub bind_addr: String,
    pub s3_port: u16,
    pub console_port: u16,
    pub data_dir: PathBuf,
    pub dataset: Option<String>,
    pub access_key: String,
    #[serde(default)]
    pub secret_key: String,
    pub tls_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDavConfig {
    pub enabled: bool,
    pub bind_addr: String,
    pub port: u16,
    pub shares: Vec<WebDavShare>,
    pub users: Vec<WebDavUser>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDavUser {
    pub username: String,
    pub password_hash: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AfsConfig {
    pub enabled: bool,
    pub cell_name: String,
    pub data_path: PathBuf,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyVaultConfig {
    pub backend: VaultBackend,
    pub vault_dir: PathBuf,
    pub usb_partition_label: String,
    pub usb_mount_point: PathBuf,
    pub tpm2_enabled: bool,
    pub auto_unlock_on_boot: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    pub preferred_agent: String,
    pub mcp_enabled: bool,
    pub openai_base_url: Option<String>,
    pub openai_model: Option<String>,
    #[serde(default)]
    pub openai_api_key: Option<String>,
    pub require_approval_for_mutations: bool,
}

impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            node_name: "clusternas".to_string(),
            server: ServerConfig {
                bind_addr: "0.0.0.0".to_string(),
                http_port: 8080,
                https_port: 8443,
                tls_cert_path: PathBuf::from("/usr/local/etc/clusternas/tls/server.crt"),
                tls_key_path: PathBuf::from("/usr/local/etc/clusternas/tls/server.key"),
                data_dir: PathBuf::from("/var/db/clusternas"),
                api_token_hash: None,
                admin_user: "admin".to_string(),
            },
            rustfs: RustFsConfig {
                enabled: true,
                binary_path: PathBuf::from("/usr/local/bin/rustfs"),
                bind_addr: "0.0.0.0".to_string(),
                s3_port: 9000,
                console_port: 9001,
                data_dir: PathBuf::from("/tank/s3"),
                dataset: Some("tank/s3".to_string()),
                access_key: "clusternas-admin".to_string(),
                secret_key: String::new(),
                tls_enabled: false,
            },
            webdav: WebDavConfig {
                enabled: true,
                bind_addr: "0.0.0.0".to_string(),
                port: 8444,
                shares: vec![],
                users: vec![],
            },
            afs: AfsConfig {
                enabled: false,
                cell_name: "clusternas.local".to_string(),
                data_path: PathBuf::from("/tank/afs"),
                notes: "Optional OpenAFS cell module (SMB and NFS remain disabled by design)"
                    .to_string(),
            },
            keyvault: KeyVaultConfig {
                backend: VaultBackend::Uninitialized,
                vault_dir: PathBuf::from("/var/db/clusternas/keyvault"),
                usb_partition_label: "CLUSTERNAS_KEY".to_string(),
                usb_mount_point: PathBuf::from("/var/run/clusternas-token"),
                tpm2_enabled: true,
                auto_unlock_on_boot: true,
            },
            agent: AgentConfig {
                preferred_agent: "agy".to_string(),
                mcp_enabled: true,
                openai_base_url: None,
                openai_model: None,
                openai_api_key: None,
                require_approval_for_mutations: true,
            },
            access: AccessControlConfig::default(),
            alerts: AlertRule::default_rules(),
        }
    }
}

impl ClusterConfig {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        let cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("parsing TOML config {}", path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let body = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Return a sanitized clone safe for plaintext export / sharing / git.
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        if !copy.rustfs.secret_key.is_empty() {
            copy.rustfs.secret_key = "<REDACTED>".to_string();
        }
        if copy.server.api_token_hash.is_some() {
            copy.server.api_token_hash = Some("<REDACTED>".to_string());
        }
        if copy.agent.openai_api_key.is_some() {
            copy.agent.openai_api_key = Some("<REDACTED>".to_string());
        }
        for u in &mut copy.webdav.users {
            u.password_hash = "<REDACTED>".to_string();
        }
        for u in &mut copy.access.users {
            if !u.password_hash.is_empty() {
                u.password_hash = "<REDACTED>".to_string();
            }
        }
        copy
    }
}
