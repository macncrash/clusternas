use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserRole {
    /// Full administrative access (users, IP whitelist, pool creation/destroy, wipe, Key Vault, backups)
    Admin,
    /// Read/Write operational access (datasets, snapshots, scrubs, SMART, S3 buckets/objects, WebDAV)
    ReadWrite,
    /// Read-only monitoring access (telemetry, disks, pools, alerts, read-only agent queries)
    ReadOnly,
}

impl UserRole {
    pub fn can_write(self) -> bool {
        matches!(self, Self::Admin | Self::ReadWrite)
    }

    pub fn is_admin(self) -> bool {
        matches!(self, Self::Admin)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthSource {
    /// Password stored as Argon2id PHC hash in ClusterNAS config (chmod 0600)
    LocalVault,
    /// Authenticated against FreeBSD system password database (/etc/master.passwd)
    SystemBsd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserAccount {
    pub username: String,
    pub role: UserRole,
    pub source: AuthSource,
    /// Argon2id hash when `source == LocalVault`; empty when `source == SystemBsd`
    #[serde(default)]
    pub password_hash: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub last_login: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicUserAccount {
    pub username: String,
    pub role: UserRole,
    pub source: AuthSource,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub last_login: Option<DateTime<Utc>>,
}

impl From<&UserAccount> for PublicUserAccount {
    fn from(u: &UserAccount) -> Self {
        Self {
            username: u.username.clone(),
            role: u.role,
            source: u.source,
            enabled: u.enabled,
            created_at: u.created_at,
            last_login: u.last_login,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessControlConfig {
    /// Require authentication for the Web UI and `/api/*` endpoints
    #[serde(default = "default_true")]
    pub auth_enabled: bool,
    /// Allow FreeBSD local system users (in `wheel` group or explicitly listed with `source = system_bsd`) to sign in
    #[serde(default = "default_true")]
    pub allow_bsd_system_auth: bool,
    /// Automatically grant `Admin` role to FreeBSD `wheel` group users when `allow_bsd_system_auth` is enabled
    #[serde(default = "default_true")]
    pub bsd_wheel_is_admin: bool,
    /// Session idle/absolute TTL in hours
    #[serde(default = "default_session_hours")]
    pub session_ttl_hours: u64,
    /// Enforce CIDR IP allowlist on `/mcp`, `/mcp/sse`, `/mcp/info`
    #[serde(default = "default_true")]
    pub mcp_ip_whitelist_enabled: bool,
    /// Require Bearer token (`mcp.token`) on `/mcp` requests from non-loopback IPs
    #[serde(default)]
    pub mcp_require_token: bool,
    /// Allowed CIDRs/IPs for MCP endpoints (e.g. `127.0.0.1/32`, `192.168.8.0/24`, `10.99.1.0/24`)
    #[serde(default = "default_mcp_cidrs")]
    pub mcp_allowed_cidrs: Vec<String>,
    /// Optional CIDR IP allowlist for Web Portal & REST API (empty = allow all)
    #[serde(default)]
    pub web_ip_whitelist_enabled: bool,
    #[serde(default = "default_mcp_cidrs")]
    pub web_allowed_cidrs: Vec<String>,
    /// Configured ClusterNAS accounts
    #[serde(default)]
    pub users: Vec<UserAccount>,
}

fn default_true() -> bool {
    true
}

fn default_session_hours() -> u64 {
    24
}

pub fn default_mcp_cidrs() -> Vec<String> {
    vec![
        "127.0.0.1/32".into(),
        "::1/128".into(),
        "192.168.0.0/16".into(),
        "10.0.0.0/8".into(),
        "172.16.0.0/12".into(),
    ]
}

impl Default for AccessControlConfig {
    fn default() -> Self {
        Self {
            auth_enabled: true,
            allow_bsd_system_auth: true,
            bsd_wheel_is_admin: true,
            session_ttl_hours: 24,
            mcp_ip_whitelist_enabled: true,
            mcp_require_token: false,
            mcp_allowed_cidrs: default_mcp_cidrs(),
            web_ip_whitelist_enabled: false,
            web_allowed_cidrs: default_mcp_cidrs(),
            users: vec![],
        }
    }
}

/// Validate a single IPv4/IPv6 address or CIDR string (e.g. `192.168.8.0/24`, `10.99.1.2`, `::1/128`).
pub fn validate_cidr(entry: &str) -> Result<String> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("CIDR entry must not be empty"));
    }
    if let Some((ip_str, prefix_str)) = trimmed.split_once('/') {
        let ip: IpAddr = ip_str
            .parse()
            .map_err(|_| anyhow!("Invalid IP address in CIDR '{trimmed}'"))?;
        let prefix: u8 = prefix_str
            .parse()
            .map_err(|_| anyhow!("Invalid prefix length in CIDR '{trimmed}'"))?;
        let max = match ip {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        if prefix > max {
            return Err(anyhow!("Prefix /{prefix} exceeds max /{max} in '{trimmed}'"));
        }
        Ok(format!("{ip}/{prefix}"))
    } else {
        let ip: IpAddr = trimmed
            .parse()
            .map_err(|_| anyhow!("Invalid IP address '{trimmed}'"))?;
        let prefix = match ip {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        Ok(format!("{ip}/{prefix}"))
    }
}

/// Check if `ip` matches any CIDR entry in `cidrs` (IPv4-mapped IPv6 addresses like `::ffff:192.168.8.1` are normalized).
pub fn ip_matches_allowlist(ip: IpAddr, cidrs: &[String]) -> bool {
    let normalized = match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };

    for raw in cidrs {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if ip_in_cidr(normalized, trimmed) {
            return true;
        }
    }
    false
}

fn ip_in_cidr(ip: IpAddr, cidr: &str) -> bool {
    let (net_str, prefix_opt) = match cidr.split_once('/') {
        Some((n, p)) => (n, p.parse::<u8>().ok()),
        None => (cidr, None),
    };
    let net: IpAddr = match net_str.parse() {
        Ok(n) => n,
        Err(_) => return false,
    };
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let prefix = prefix_opt.unwrap_or(32);
            if prefix > 32 {
                return false;
            }
            let mask: u32 = if prefix == 0 {
                0
            } else {
                !0u32 << (32 - prefix)
            };
            (u32::from(a) & mask) == (u32::from(b) & mask)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let prefix = prefix_opt.unwrap_or(128);
            if prefix > 128 {
                return false;
            }
            let mask: u128 = if prefix == 0 {
                0
            } else {
                !0u128 << (128 - prefix)
            };
            (u128::from(a) & mask) == (u128::from(b) & mask)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidr_matching_ipv4_ipv6_and_mapped() {
        let list = vec![
            "127.0.0.1/32".into(),
            "192.168.8.0/24".into(),
            "10.99.1.0/24".into(),
            "::1/128".into(),
        ];
        assert!(ip_matches_allowlist("127.0.0.1".parse().unwrap(), &list));
        assert!(ip_matches_allowlist("192.168.8.42".parse().unwrap(), &list));
        assert!(ip_matches_allowlist("::ffff:192.168.8.42".parse().unwrap(), &list));
        assert!(ip_matches_allowlist("10.99.1.2".parse().unwrap(), &list));
        assert!(ip_matches_allowlist("::1".parse().unwrap(), &list));
        assert!(!ip_matches_allowlist("192.168.9.1".parse().unwrap(), &list));
        assert!(!ip_matches_allowlist("8.8.8.8".parse().unwrap(), &list));
    }

    #[test]
    fn validate_cidr_rejects_bad_input() {
        assert_eq!(validate_cidr("192.168.8.101").unwrap(), "192.168.8.101/32");
        assert_eq!(validate_cidr("10.99.1.0/24").unwrap(), "10.99.1.0/24");
        assert!(validate_cidr("192.168.8.0/33").is_err());
        assert!(validate_cidr("not-an-ip").is_err());
    }
}
