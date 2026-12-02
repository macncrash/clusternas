# ClusterNAS

**Agentic-first, open-source (MIT) NAS platform built in Rust for FreeBSD.**

ClusterNAS ships as a single self-contained Rust daemon with a captured React/TypeScript Web UI embedded directly in the binary—giving you FreeNAS/TrueNAS-class ZFS storage management without legacy SMB/NFS sprawl, paired with native **RustFS (S3)** object storage, embedded **WebDAV**, optional **AFS**, **Hardware Token + TPM 2.0 Encryption Key Vault**, a **built-in AI Agent console**, and a native **MCP (Model Context Protocol) Server** for real-time telemetry and alert subscriptions.

---

## Key Features

- **Captured Single-Binary Web UI (Rust + Embedded SPA)** — Served natively over HTTPS/HTTP via Axum with real-time SSE telemetry and zero Node runtime dependency in production.
- **Full ZFS Storage & Drive Bay Management** — Visual NVMe/SATA drive bay map with live `smartctl` health & temperatures, interactive Pool Creation Wizard (`RAIDZ2`, `RAIDZ1`, `Mirror`, `Stripe`, NVMe cache/log), Dataset CRUD, Snapshots & Rollbacks, and online Scrubs.
- **Modern File Sharing (No SMB, No NFS)**
  - **RustFS (S3)** — Primary high-performance S3-compatible object store with bucket CRUD, built-in object browser, presigned URLs, and copyable `aws` / `rclone` / `rc` snippets.
  - **WebDAV** — Built-in Rust WebDAV server mapped directly to ZFS datasets (native macOS Finder `Cmd+K` and Linux mount support).
  - **AFS** — Optional pluggable OpenAFS cell configuration module.
  - **Legacy Protocol Guardrail** — Disables SMB and NFS cleanly and alerts if either is re-enabled.
- **Hardware Token & TPM 2.0 Key Vault** — Stores AES-256-GCM volume encryption keys sealed to a removable USB hardware token and/or onboard TPM 2.0 (`/dev/tpm0`), with FreeBSD `rc.d/clusternas_unlock` boot unlock and guided boot-disk GELI (`nda*p*.eli`) USB keyfile migration.
- **Agentic-First BSD Stack & Built-in MCP Server**
  - Interactive installer offers to install & wire `agy`, `claude`, `codex`, or `opencode`.
  - Built-in Web UI Agent Console with human-in-the-loop approval gates for mutating operations.
  - Native MCP Server (`/mcp` Streamable HTTP + `/mcp/sse` alert subscriptions + `clusternas-mcp` stdio bridge) exposing 14 NAS tools and 6 live telemetry/alert resources.
- **Config Backup & Restore** — Export redacted JSON (safe for version control) or Argon2id + AES-256-GCM encrypted `.cnas.enc` full bundles with dry-run diff preview on restore.

---

## Quick Install on FreeBSD

```sh
curl -fsSL https://raw.githubusercontent.com/macncrash/clusternas/main/scripts/install.sh | sudo sh
```

Or from a local checkout on your FreeBSD NAS:

```sh
git clone https://github.com/macncrash/clusternas.git
cd clusternas
sudo sh scripts/install.sh --repo-dir "$(pwd)"
```

All generated TLS certificates, RustFS keys, MCP tokens, and Hardware Key Vault material are stored under `/usr/local/etc/clusternas/` and `/var/db/clusternas/` with `0600` permissions and are **never** stored in this repository.

---

## Architecture

```
crates/
  clusternas-core      # Domain models, config schema, AlertEngine, encrypted BackupBundle
  clusternas-sys       # FreeBSD ZFS / GELI / GEOM / SMART / USB / rc.d backend + MockBackend
  clusternas-keyvault  # USB Hardware Token + TPM 2.0 Key Vault & GELI boot migration
  clusternas-webdav    # Embedded Rust WebDAV server (dav-server)
  clusternas-mcp       # MCP JSON-RPC 2.0 server (HTTP/SSE + stdio binary) & S3 SigV4 client
  clusternas-server    # Main Axum HTTPS/HTTP daemon, Agent Console bridge, embedded UI
ui/                    # React + TypeScript + Tailwind SPA (embedded via rust-embed)
rc.d/                  # FreeBSD rc.d scripts (clusternas, clusternas_rustfs, clusternas_unlock)
scripts/install.sh     # One-file FreeBSD installer with agentic onboarding
```

---

## License

MIT — see [LICENSE](LICENSE).
