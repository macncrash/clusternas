#!/bin/sh
# ClusterNAS Single-File FreeBSD Installer (MIT License)
# https://github.com/macncrash/clusternas
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/macncrash/clusternas/main/scripts/install.sh | sudo sh
#   sudo sh scripts/install.sh [--repo-dir /path/to/clusternas] [--agent agy|claude|codex|opencode|none] [--non-interactive]

set -eu

REPO_URL="${CLUSTERNAS_REPO:-https://github.com/macncrash/clusternas.git}"
REPO_DIR=""
AGENT_CHOICE=""
NON_INTERACTIVE=0
SKIP_BUILD=0
CONFIG_DIR="/usr/local/etc/clusternas"
DATA_DIR="/var/db/clusternas"
TLS_DIR="${CONFIG_DIR}/tls"
BIN_DIR="/usr/local/bin"
RCD_DIR="/usr/local/etc/rc.d"

while [ $# -gt 0 ]; do
    case "$1" in
        --repo-dir)
            REPO_DIR="$2"; shift 2 ;;
        --agent)
            AGENT_CHOICE="$2"; shift 2 ;;
        --non-interactive)
            NON_INTERACTIVE=1; shift ;;
        --skip-build)
            SKIP_BUILD=1; shift ;;
        -h|--help)
            cat <<'EOF'
ClusterNAS FreeBSD Installer
Options:
  --repo-dir <path>      Use an existing local checkout instead of cloning from GitHub
  --agent <name>         Agent to install & wire to MCP: agy | claude | codex | opencode | none
  --non-interactive      Skip interactive prompts (uses safe defaults)
EOF
            exit 0 ;;
        *)
            echo "Unknown option: $1" >&2; exit 1 ;;
    esac
done

log()  { printf "\033[1;36m[clusternas]\033[0m %s\n" "$*"; }
warn() { printf "\033[1;33m[warning]\033[0m %s\n" "$*" >&2; }
err()  { printf "\033[1;31m[error]\033[0m %s\n" "$*" >&2; exit 1; }

[ "$(uname -s)" = "FreeBSD" ] || err "ClusterNAS targets FreeBSD (detected: $(uname -s))"
[ "$(id -u)" -eq 0 ] || err "Please run as root (e.g. via sudo sh install.sh)"

HOST_NAME="$(hostname -s 2>/dev/null || echo clusternas)"
log "Installing ClusterNAS on FreeBSD host '${HOST_NAME}' ($(freebsd-version -u 2>/dev/null || uname -r))"

# 1. Install FreeBSD dependencies
log "Installing system packages (rust, rustfs, smartmontools, tpm2-tools, libfido2, npm, git, pkgconf)..."
export IGNORE_OSVERSION=yes
pkg update -q || warn "pkg update returned warnings; continuing"
pkg install -y rust smartmontools tpm2-tools libfido2 git pkgconf || err "Core package install failed"
pkg install -y rustfs || warn "rustfs package unavailable; you may build rustfs from https://github.com/rustfs/rustfs"
pkg install -y npm-node24 || pkg install -y npm || warn "npm install skipped; prebuilt UI required"

# 2. Obtain source checkout
if [ -z "${REPO_DIR}" ]; then
    if [ -f "./Cargo.toml" ] && [ -d "./crates/clusternas-server" ]; then
        REPO_DIR="$(pwd)"
    else
        REPO_DIR="/usr/local/src/clusternas"
        if [ -d "${REPO_DIR}/.git" ]; then
            log "Updating existing checkout in ${REPO_DIR}..."
            git -C "${REPO_DIR}" pull --ff-only || true
        else
            log "Cloning ${REPO_URL} into ${REPO_DIR}..."
            git clone "${REPO_URL}" "${REPO_DIR}"
        fi
    fi
fi

# 3. Build captured Web UI
if [ "${SKIP_BUILD}" -eq 0 ] && [ -d "${REPO_DIR}/ui" ] && command -v npm >/dev/null 2>&1; then
    log "Building captured Web UI in ${REPO_DIR}/ui..."
    (cd "${REPO_DIR}/ui" && npm ci --no-audit --no-fund 2>/dev/null || npm install --no-audit --no-fund)
    if [ -f "${REPO_DIR}/ui/node_modules/esbuild/install.js" ]; then
        node "${REPO_DIR}/ui/node_modules/esbuild/install.js" >/dev/null 2>&1 || true
    fi
    (cd "${REPO_DIR}/ui" && npm run build)
fi

# 4. Build Rust binaries natively on this NAS
if [ "${SKIP_BUILD}" -eq 0 ]; then
    log "Compiling ClusterNAS release binaries natively (this may take a few minutes)..."
    (cd "${REPO_DIR}" && cargo build --release --bin clusternas-server --bin clusternas-mcp)
fi

install -d -m 0755 "${BIN_DIR}"
install -m 0755 "${REPO_DIR}/target/release/clusternas-server" "${BIN_DIR}/clusternas-server"
install -m 0755 "${REPO_DIR}/target/release/clusternas-mcp" "${BIN_DIR}/clusternas-mcp"
log "Installed binaries into ${BIN_DIR}"

# 5. Directories, TLS certs, and generated runtime secrets (never stored in git)
install -d -m 0750 "${CONFIG_DIR}" "${TLS_DIR}" "${DATA_DIR}" "${DATA_DIR}/keyvault" "${DATA_DIR}/backups"

if [ ! -f "${TLS_DIR}/server.crt" ] || [ ! -f "${TLS_DIR}/server.key" ]; then
    log "Generating self-signed TLS certificate for ${HOST_NAME}..."
    SAN="DNS:${HOST_NAME},DNS:${HOST_NAME}.local,DNS:localhost,IP:127.0.0.1"
    for ip in $(ifconfig | awk '/inet / && $2 != "127.0.0.1" {print $2}'); do
        SAN="${SAN},IP:${ip}"
    done
    openssl req -x509 -newkey rsa:4096 -sha256 -days 3650 -nodes \
        -keyout "${TLS_DIR}/server.key" \
        -out "${TLS_DIR}/server.crt" \
        -subj "/CN=${HOST_NAME}/O=ClusterNAS" \
        -addext "subjectAltName=${SAN}" >/dev/null 2>&1
    chmod 0600 "${TLS_DIR}/server.key"
    chmod 0644 "${TLS_DIR}/server.crt"
fi

# Generate fresh RustFS credentials & MCP token if not already present
RUSTFS_ENV="${CONFIG_DIR}/rustfs.env"
if [ ! -f "${RUSTFS_ENV}" ]; then
    S3_ACCESS="cnas$(openssl rand -hex 6)"
    S3_SECRET="$(openssl rand -hex 24)"
    cat > "${RUSTFS_ENV}" <<EOF
RUSTFS_ACCESS_KEY=${S3_ACCESS}
RUSTFS_SECRET_KEY=${S3_SECRET}
RUSTFS_ADDRESS=0.0.0.0:9000
RUSTFS_CONSOLE_ADDRESS=0.0.0.0:9001
RUSTFS_CONSOLE_ENABLE=true
RUSTFS_VOLUMES=/tank/s3
EOF
    chmod 0600 "${RUSTFS_ENV}"
    log "Generated local RustFS credentials in ${RUSTFS_ENV} (chmod 0600)"
fi

MCP_TOKEN_FILE="${CONFIG_DIR}/mcp.token"
if [ ! -f "${MCP_TOKEN_FILE}" ]; then
    MCP_TOKEN="cnas_mcp_$(openssl rand -hex 24)"
    printf "%s\n" "${MCP_TOKEN}" > "${MCP_TOKEN_FILE}"
    chmod 0600 "${MCP_TOKEN_FILE}"
    log "Generated local MCP Bearer token in ${MCP_TOKEN_FILE} (chmod 0600)"
else
    MCP_TOKEN="$(cat "${MCP_TOKEN_FILE}")"
fi

# Seed initial config.toml if absent
CONFIG_FILE="${CONFIG_DIR}/config.toml"
if [ ! -f "${CONFIG_FILE}" ]; then
    . "${RUSTFS_ENV}"
    TOKEN_HASH="$(printf "%s" "${MCP_TOKEN}" | sha256 -q)"
    cat > "${CONFIG_FILE}" <<EOF
schema_version = 1
node_name = "${HOST_NAME}"
alerts = []

[server]
bind_addr = "0.0.0.0"
http_port = 8080
https_port = 8443
tls_cert_path = "${TLS_DIR}/server.crt"
tls_key_path = "${TLS_DIR}/server.key"
data_dir = "${DATA_DIR}"
api_token_hash = "${TOKEN_HASH}"
admin_user = "admin"

[rustfs]
enabled = true
binary_path = "/usr/local/bin/rustfs"
bind_addr = "0.0.0.0"
s3_port = 9000
console_port = 9001
data_dir = "/tank/s3"
dataset = "tank/s3"
access_key = "${RUSTFS_ACCESS_KEY}"
secret_key = "${RUSTFS_SECRET_KEY}"
tls_enabled = false

[webdav]
enabled = true
bind_addr = "0.0.0.0"
port = 8444
shares = []
users = []

[afs]
enabled = false
cell_name = "${HOST_NAME}.local"
data_path = "/tank/afs"
notes = "Optional OpenAFS cell module (SMB and NFS disabled by policy)"

[keyvault]
backend = "uninitialized"
vault_dir = "${DATA_DIR}/keyvault"
usb_partition_label = "CLUSTERNAS_KEY"
usb_mount_point = "/var/run/clusternas-token"
tpm2_enabled = true
auto_unlock_on_boot = true

[agent]
preferred_agent = "agy"
mcp_enabled = true
require_approval_for_mutations = true

[access]
auth_enabled = true
allow_bsd_system_auth = true
bsd_wheel_is_admin = true
session_ttl_hours = 24
mcp_ip_whitelist_enabled = true
mcp_require_token = false
mcp_allowed_cidrs = ["127.0.0.1/32", "::1/128", "192.168.0.0/16", "10.0.0.0/8", "172.16.0.0/12"]
web_ip_whitelist_enabled = false
web_allowed_cidrs = ["127.0.0.1/32", "::1/128", "192.168.0.0/16", "10.0.0.0/8", "172.16.0.0/12"]
users = []
EOF
    chmod 0600 "${CONFIG_FILE}"
    log "Created initial ClusterNAS config at ${CONFIG_FILE}"
fi

# 6. Disable legacy SMB and NFS protocols
log "Enforcing protocol policy: disabling SMB and NFS..."
for svc in nfsd mountd rpcbind nfsuserd samba_server; do
    service "${svc}" onestop >/dev/null 2>&1 || true
done
sysrc -q nfs_server_enable="NO" mountd_enable="NO" rpcbind_enable="NO" \
    nfsv4_server_enable="NO" nfsuserd_enable="NO" samba_server_enable="NO" >/dev/null 2>&1 || true

# 7. Install FreeBSD rc.d scripts
install -d -m 0755 "${RCD_DIR}"
install -m 0755 "${REPO_DIR}/rc.d/clusternas" "${RCD_DIR}/clusternas"
install -m 0755 "${REPO_DIR}/rc.d/clusternas_rustfs" "${RCD_DIR}/clusternas_rustfs"
install -m 0755 "${REPO_DIR}/rc.d/clusternas_unlock" "${RCD_DIR}/clusternas_unlock"

sysrc -q clusternas_enable="YES" clusternas_unlock_enable="YES" clusternas_rustfs_enable="YES" >/dev/null

# Optional urandom.ssh + urandom.ai entropy wall services (when binaries are installed)
if [ -x /usr/local/bin/urandom-devd ] && [ -f "${REPO_DIR}/rc.d/urandom_devd" ]; then
    install -m 0755 "${REPO_DIR}/rc.d/urandom_devd" "${RCD_DIR}/urandom_devd"
    sysrc -q urandom_devd_enable="YES" >/dev/null
fi
if [ -x /usr/local/bin/urandom-server ] && [ -f "${REPO_DIR}/rc.d/urandom_server" ]; then
    install -m 0755 "${REPO_DIR}/rc.d/urandom_server" "${RCD_DIR}/urandom_server"
    sysrc -q urandom_server_enable="YES" >/dev/null
fi

# 8. Agentic-First Onboarding: offer to install & connect the user's AI agent
if [ -z "${AGENT_CHOICE}" ] && [ "${NON_INTERACTIVE}" -eq 0 ] && [ -t 0 ]; then
    printf "\n\033[1;35m=== Agentic-First BSD Setup ===\033[0m\n"
    printf "Choose an AI agent to install & connect to ClusterNAS MCP:\n"
    printf "  1) agy (Antigravity CLI) [recommended]\n"
    printf "  2) claude (Claude Code)\n"
    printf "  3) codex (OpenAI Codex CLI)\n"
    printf "  4) opencode\n"
    printf "  5) none (configure later in Web UI)\n"
    printf "Select [1-5]: "
    read -r ans || ans="5"
    case "${ans}" in
        1) AGENT_CHOICE="agy" ;;
        2) AGENT_CHOICE="claude" ;;
        3) AGENT_CHOICE="codex" ;;
        4) AGENT_CHOICE="opencode" ;;
        *) AGENT_CHOICE="none" ;;
    esac
fi

install_agent() {
    case "$1" in
        agy)
            if ! command -v agy >/dev/null 2>&1; then
                log "Installing Antigravity CLI (agy)..."
                npm install -g @google/antigravity-cli 2>/dev/null || warn "Install agy manually or verify npm registry availability."
            fi
            ;;
        claude)
            if ! command -v claude >/dev/null 2>&1; then
                log "Installing Claude Code..."
                npm install -g @anthropic-ai/claude-code || warn "Claude Code npm install returned non-zero."
            fi
            ;;
        codex)
            if ! command -v codex >/dev/null 2>&1; then
                log "Installing Codex CLI..."
                npm install -g @openai/codex || warn "Codex npm install returned non-zero."
            fi
            ;;
        opencode)
            if ! command -v opencode >/dev/null 2>&1; then
                log "Installing OpenCode..."
                npm install -g opencode-ai || warn "OpenCode npm install returned non-zero."
            fi
            ;;
        none|"")
            return 0 ;;
    esac

    # Write reusable MCP client configuration snippet
    MCP_CLIENT_CFG="${CONFIG_DIR}/mcp-client-config.json"
    cat > "${MCP_CLIENT_CFG}" <<EOF
{
  "mcpServers": {
    "clusternas": {
      "command": "/usr/local/bin/clusternas-mcp",
      "args": [
        "--url", "https://127.0.0.1:8443/mcp",
        "--token-file", "${MCP_TOKEN_FILE}",
        "--insecure"
      ]
    }
  }
}
EOF
    chmod 0640 "${MCP_CLIENT_CFG}"
    log "Wrote MCP client integration snippet to ${MCP_CLIENT_CFG}"
}

install_agent "${AGENT_CHOICE:-none}"

# 9. Start ClusterNAS
log "Starting ClusterNAS services..."
service clusternas restart || service clusternas start
if [ -d "/tank/s3" ]; then
    service clusternas_rustfs restart || service clusternas_rustfs start || warn "RustFS will start once /tank/s3 dataset is provisioned in the Web UI."
fi

PRIMARY_IP="$(ifconfig | awk '/inet / && $2 != "127.0.0.1" {print $2; exit}')"
printf "\n\033[1;32m========================================================\033[0m\n"
printf "\033[1;32m  ClusterNAS installed & running on %s\033[0m\n" "${HOST_NAME}"
printf "  Web UI (HTTPS): https://%s:8443\n" "${PRIMARY_IP:-127.0.0.1}"
printf "  Web UI (HTTP):  http://%s:8080\n" "${PRIMARY_IP:-127.0.0.1}"
printf "  MCP Endpoint:   https://%s:8443/mcp\n" "${PRIMARY_IP:-127.0.0.1}"
printf "  RustFS S3 API:  http://%s:9000\n" "${PRIMARY_IP:-127.0.0.1}"
printf "  WebDAV Server:  http://%s:8444\n" "${PRIMARY_IP:-127.0.0.1}"
printf "  Secrets stored: %s (chmod 0600, never committed)\n" "${CONFIG_DIR}"
printf "\033[1;32m========================================================\033[0m\n"
