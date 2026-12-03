import { useEffect, useState } from "react";
import {
  KeyRound,
  LogOut,
  Network,
  Plus,
  Save,
  Shield,
  ShieldCheck,
  Trash2,
  UserPlus,
  Users,
  X,
} from "lucide-react";
import type {
  AccessConfigResponse,
  AuthSource,
  AuthUser,
  UserRole,
} from "../types/api";
import { api } from "../lib/api";
import { formatRelativeTime } from "../lib/format";
import { Badge, Button, EmptyState, Panel, PanelHeader } from "../components/ui";

const ROLE_LABELS: Record<UserRole, { label: string; desc: string; tone: "cyan" | "amber" | "neutral" }> = {
  admin: {
    label: "Admin (Full)",
    desc: "Full NAS control: storage, wipes, Key Vault, users, IP allowlists, backups",
    tone: "cyan",
  },
  read_write: {
    label: "Read / Write",
    desc: "Create datasets/snapshots, run scrubs & SMART tests, manage S3 & WebDAV",
    tone: "amber",
  },
  read_only: {
    label: "Read-Only",
    desc: "View telemetry, drives, pools, alerts, and run read-only Agent queries",
    tone: "neutral",
  },
};

export function AccessPage({
  currentUser,
  onNotify,
}: {
  currentUser: AuthUser | null;
  onNotify: (
    tone: "info" | "success" | "warning" | "error",
    title: string,
    detail?: string
  ) => void;
}) {
  const [cfg, setCfg] = useState<AccessConfigResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [savingSettings, setSavingSettings] = useState(false);

  // Settings form state
  const [authEnabled, setAuthEnabled] = useState(true);
  const [allowBsd, setAllowBsd] = useState(true);
  const [bsdWheelAdmin, setBsdWheelAdmin] = useState(true);
  const [ttlHours, setTtlHours] = useState(24);
  const [mcpIpEnabled, setMcpIpEnabled] = useState(true);
  const [mcpReqToken, setMcpReqToken] = useState(false);
  const [mcpCidrs, setMcpCidrs] = useState<string[]>([]);
  const [newMcpCidr, setNewMcpCidr] = useState("");
  const [webIpEnabled, setWebIpEnabled] = useState(false);
  const [webCidrs, setWebCidrs] = useState<string[]>([]);
  const [newWebCidr, setNewWebCidr] = useState("");

  // Create user form
  const [newUsername, setNewUsername] = useState("");
  const [newRole, setNewRole] = useState<UserRole>("read_write");
  const [newSource, setNewSource] = useState<AuthSource>("local_vault");
  const [newPassword, setNewPassword] = useState("");
  const [creatingUser, setCreatingUser] = useState(false);

  // Reset password state
  const [resetTarget, setResetTarget] = useState<string | null>(null);
  const [resetPassword, setResetPassword] = useState("");

  const loadConfig = async () => {
    setLoading(true);
    try {
      const data = await api.getAccessConfig();
      setCfg(data);
      setAuthEnabled(data.auth_enabled);
      setAllowBsd(data.allow_bsd_system_auth);
      setBsdWheelAdmin(data.bsd_wheel_is_admin);
      setTtlHours(data.session_ttl_hours);
      setMcpIpEnabled(data.mcp_ip_whitelist_enabled);
      setMcpReqToken(data.mcp_require_token);
      setMcpCidrs(data.mcp_allowed_cidrs);
      setWebIpEnabled(data.web_ip_whitelist_enabled);
      setWebCidrs(data.web_allowed_cidrs);
    } catch (e) {
      onNotify("error", "Failed to load Access Control settings", String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void loadConfig();
  }, []);

  const handleSaveSettings = async () => {
    setSavingSettings(true);
    try {
      await api.updateAccessSettings({
        auth_enabled: authEnabled,
        allow_bsd_system_auth: allowBsd,
        bsd_wheel_is_admin: bsdWheelAdmin,
        session_ttl_hours: ttlHours,
        mcp_ip_whitelist_enabled: mcpIpEnabled,
        mcp_require_token: mcpReqToken,
        mcp_allowed_cidrs: mcpCidrs,
        web_ip_whitelist_enabled: webIpEnabled,
        web_allowed_cidrs: webCidrs,
      });
      onNotify("success", "Access control & IP allowlists saved");
      await loadConfig();
    } catch (e) {
      onNotify("error", "Failed to save security policy", String(e));
    } finally {
      setSavingSettings(false);
    }
  };

  const handleCreateUser = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newUsername.trim()) return;
    setCreatingUser(true);
    try {
      await api.createAccessUser({
        username: newUsername.trim(),
        role: newRole,
        source: newSource,
        password: newSource === "local_vault" ? newPassword : undefined,
        enabled: true,
      });
      onNotify("success", `Created account '${newUsername.trim()}'`, ROLE_LABELS[newRole].label);
      setNewUsername("");
      setNewPassword("");
      await loadConfig();
    } catch (e) {
      onNotify("error", "Failed to create account", String(e));
    } finally {
      setCreatingUser(false);
    }
  };

  const handleRoleChange = async (username: string, role: UserRole) => {
    try {
      await api.updateAccessUser(username, { role });
      onNotify("success", `Updated '${username}' role`, ROLE_LABELS[role].label);
      await loadConfig();
    } catch (e) {
      onNotify("error", "Role update failed", String(e));
    }
  };

  const handleToggleEnabled = async (username: string, enabled: boolean) => {
    try {
      await api.updateAccessUser(username, { enabled });
      onNotify("info", `${enabled ? "Enabled" : "Disabled"} account '${username}'`);
      await loadConfig();
    } catch (e) {
      onNotify("error", "Account update failed", String(e));
    }
  };

  const handleResetPassword = async (username: string) => {
    try {
      await api.updateAccessUser(username, { password: resetPassword });
      onNotify("success", `Password updated for '${username}'`);
      setResetTarget(null);
      setResetPassword("");
    } catch (e) {
      onNotify("error", "Password reset failed", String(e));
    }
  };

  const handleDeleteUser = async (username: string) => {
    try {
      await api.deleteAccessUser(username);
      onNotify("warning", `Deleted account '${username}'`);
      await loadConfig();
    } catch (e) {
      onNotify("error", "Failed to delete account", String(e));
    }
  };

  const handleRevokeSessions = async () => {
    try {
      const res = await api.revokeAllSessions();
      onNotify("info", `Revoked ${res.revoked} other active session(s)`);
      await loadConfig();
    } catch (e) {
      onNotify("error", "Failed to revoke sessions", String(e));
    }
  };

  const addCidr = (
    value: string,
    list: string[],
    setList: (v: string[]) => void,
    clear: () => void
  ) => {
    const trimmed = value.trim();
    if (!trimmed) return;
    if (!list.includes(trimmed)) {
      setList([...list, trimmed]);
    }
    clear();
  };

  if (currentUser && currentUser.role !== "admin") {
    return (
      <Panel className="p-6">
        <EmptyState
          icon={<Shield className="w-7 h-7 text-warn-fg" />}
          title="Administrator Role Required"
          description={`Signed in as '${currentUser.username}' (${ROLE_LABELS[currentUser.role].label}). Only Admin accounts can manage users, RBAC roles, FreeBSD system login, and MCP/Web IP allowlists.`}
        />
      </Panel>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-ink-1 tracking-tight">
            Users, RBAC Roles & IP Allowlists
          </h1>
          <p className="text-xs text-ink-2">
            Role-based portal access (Admin / Read-Write / Read-Only), FreeBSD /etc/master.passwd integration, and CIDR IP allowlists for MCP & Web API
          </p>
        </div>
        <div className="flex items-center gap-2">
          {cfg && (
            <Badge tone="neutral">Your IP: {cfg.client_ip}</Badge>
          )}
          <Button
            variant="primary"
            disabled={savingSettings || loading}
            onClick={() => void handleSaveSettings()}
          >
            <Save className="w-3.5 h-3.5" />
            {savingSettings ? "Saving..." : "Save Security Policy"}
          </Button>
        </div>
      </div>

      {/* Role Legend Strip */}
      <div className="grid grid-cols-1 md:grid-cols-3 gap-3.5">
        {(["admin", "read_write", "read_only"] as UserRole[]).map((role) => (
          <Panel key={role} className="p-3.5 space-y-1">
            <div className="flex items-center justify-between">
              <Badge tone={ROLE_LABELS[role].tone}>{ROLE_LABELS[role].label}</Badge>
              <span className="text-[11px] font-mono text-ink-3">
                {cfg?.users.filter((u) => u.role === role).length ?? 0} users
              </span>
            </div>
            <p className="text-xs text-ink-2 pt-1">{ROLE_LABELS[role].desc}</p>
          </Panel>
        ))}
      </div>

      {/* Accounts Manager + Create User */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-5">
        <div className="xl:col-span-8">
          <Panel>
            <PanelHeader
              title="User Accounts"
              subtitle="ClusterNAS Argon2id vault accounts & mapped FreeBSD local users"
              icon={<Users className="w-4 h-4" />}
            />
            <div className="p-4">
              {!cfg || cfg.users.length === 0 ? (
                <EmptyState
                  icon={<Users className="w-6 h-6" />}
                  title="No explicit ClusterNAS accounts configured"
                  description="Create an Admin, Read/Write, or Read-Only account on the right, or sign in with a FreeBSD wheel system account."
                />
              ) : (
                <div className="overflow-x-auto">
                  <table className="w-full text-xs">
                    <thead>
                      <tr className="border-b border-line text-[11px] font-mono uppercase text-ink-3 text-left">
                        <th className="py-2 pr-3">Account</th>
                        <th className="py-2 px-3">Auth Source</th>
                        <th className="py-2 px-3">Role</th>
                        <th className="py-2 px-3">Status</th>
                        <th className="py-2 pl-3 text-right">Actions</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-line">
                      {cfg.users.map((u) => (
                        <tr key={u.username}>
                          <td className="py-2.5 pr-3">
                            <div className="font-mono font-semibold text-ink-1">
                              {u.username}
                              {currentUser?.username === u.username && (
                                <span className="ml-1.5 text-[10px] text-signal">(you)</span>
                              )}
                            </div>
                            <div className="text-[10px] font-mono text-ink-3">
                              {u.last_login
                                ? `Last login ${formatRelativeTime(u.last_login)}`
                                : "Never signed in"}
                            </div>
                          </td>
                          <td className="py-2.5 px-3">
                            <Badge tone={u.source === "system_bsd" ? "emerald" : "neutral"}>
                              {u.source === "system_bsd" ? "FreeBSD passwd" : "Local Vault"}
                            </Badge>
                          </td>
                          <td className="py-2.5 px-3">
                            <select
                              value={u.role}
                              onChange={(e) =>
                                void handleRoleChange(u.username, e.target.value as UserRole)
                              }
                              className="bg-well border border-line-strong rounded px-2 py-1 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
                            >
                              <option value="admin">Admin (Full)</option>
                              <option value="read_write">Read / Write</option>
                              <option value="read_only">Read-Only</option>
                            </select>
                          </td>
                          <td className="py-2.5 px-3">
                            <button
                              onClick={() => void handleToggleEnabled(u.username, !u.enabled)}
                              className="focus:outline-none"
                            >
                              <Badge tone={u.enabled ? "emerald" : "rose"} dot>
                                {u.enabled ? "ACTIVE" : "DISABLED"}
                              </Badge>
                            </button>
                          </td>
                          <td className="py-2.5 pl-3 text-right">
                            <div className="inline-flex items-center gap-1.5">
                              {u.source === "local_vault" && (
                                <Button
                                  size="xs"
                                  variant="secondary"
                                  onClick={() => {
                                    setResetTarget(resetTarget === u.username ? null : u.username);
                                    setResetPassword("");
                                  }}
                                >
                                  <KeyRound className="w-3 h-3" />
                                  Password
                                </Button>
                              )}
                              <Button
                                size="xs"
                                variant="danger"
                                disabled={currentUser?.username === u.username}
                                onClick={() => void handleDeleteUser(u.username)}
                              >
                                <Trash2 className="w-3 h-3" />
                              </Button>
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}

              {resetTarget && (
                <div className="mt-4 p-3 rounded bg-well border border-line-strong flex flex-wrap items-center gap-2">
                  <span className="text-xs font-mono text-ink-1">
                    Reset password for <strong>{resetTarget}</strong>:
                  </span>
                  <input
                    type="password"
                    value={resetPassword}
                    onChange={(e) => setResetPassword(e.target.value)}
                    placeholder="New password (min 8 chars)"
                    className="flex-1 min-w-[180px] bg-surface border border-line-strong rounded px-2.5 py-1 text-xs font-mono text-ink-1"
                  />
                  <Button
                    size="xs"
                    variant="primary"
                    disabled={resetPassword.length < 8}
                    onClick={() => void handleResetPassword(resetTarget)}
                  >
                    Update
                  </Button>
                  <Button size="xs" variant="ghost" onClick={() => setResetTarget(null)}>
                    Cancel
                  </Button>
                </div>
              )}
            </div>
          </Panel>
        </div>

        {/* Create User Panel */}
        <div className="xl:col-span-4">
          <Panel>
            <PanelHeader
              title="Add Account"
              subtitle="Create vault user or bind local FreeBSD account"
              icon={<UserPlus className="w-4 h-4" />}
            />
            <form onSubmit={(e) => void handleCreateUser(e)} className="p-4 space-y-3">
              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-3 mb-1">
                  Auth Source
                </label>
                <div className="grid grid-cols-2 gap-1.5">
                  <button
                    type="button"
                    onClick={() => setNewSource("local_vault")}
                    className={`px-2.5 py-1.5 rounded text-xs font-mono border ${
                      newSource === "local_vault"
                        ? "bg-signal-soft border-signal-border text-signal font-semibold"
                        : "bg-well border-line text-ink-2"
                    }`}
                  >
                    Local Vault
                  </button>
                  <button
                    type="button"
                    onClick={() => setNewSource("system_bsd")}
                    className={`px-2.5 py-1.5 rounded text-xs font-mono border ${
                      newSource === "system_bsd"
                        ? "bg-signal-soft border-signal-border text-signal font-semibold"
                        : "bg-well border-line text-ink-2"
                    }`}
                  >
                    FreeBSD passwd
                  </button>
                </div>
              </div>

              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-3 mb-1">
                  Username
                </label>
                {newSource === "system_bsd" && (cfg?.local_bsd_users.length ?? 0) > 0 ? (
                  <select
                    value={newUsername}
                    onChange={(e) => setNewUsername(e.target.value)}
                    required
                    className="w-full bg-well border border-line-strong rounded px-2.5 py-1.5 text-xs font-mono text-ink-1"
                  >
                    <option value="">Select FreeBSD user...</option>
                    {cfg?.local_bsd_users.map((bu) => (
                      <option key={bu.username} value={bu.username}>
                        {bu.username} (uid {bu.uid}{bu.in_wheel ? ", wheel" : ""})
                      </option>
                    ))}
                  </select>
                ) : (
                  <input
                    type="text"
                    required
                    value={newUsername}
                    onChange={(e) => setNewUsername(e.target.value)}
                    placeholder="e.g. operator1 or auditor"
                    className="w-full bg-well border border-line-strong rounded px-2.5 py-1.5 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
                  />
                )}
              </div>

              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-3 mb-1">
                  Role
                </label>
                <select
                  value={newRole}
                  onChange={(e) => setNewRole(e.target.value as UserRole)}
                  className="w-full bg-well border border-line-strong rounded px-2.5 py-1.5 text-xs font-mono text-ink-1"
                >
                  <option value="admin">Admin (Full)</option>
                  <option value="read_write">Read / Write</option>
                  <option value="read_only">Read-Only</option>
                </select>
              </div>

              {newSource === "local_vault" ? (
                <div>
                  <label className="block text-[11px] font-mono uppercase text-ink-3 mb-1">
                    Password (Argon2id hashed)
                  </label>
                  <input
                    type="password"
                    required
                    minLength={8}
                    value={newPassword}
                    onChange={(e) => setNewPassword(e.target.value)}
                    placeholder="Minimum 8 characters"
                    className="w-full bg-well border border-line-strong rounded px-2.5 py-1.5 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
                  />
                </div>
              ) : (
                <div className="p-2.5 rounded bg-well border border-line text-[11px] text-ink-2">
                  Password is verified directly against FreeBSD{" "}
                  <code className="font-mono text-ink-1">/etc/master.passwd</code>{" "}
                  via <code className="font-mono text-ink-1">crypt(3)</code>.
                </div>
              )}

              <Button
                type="submit"
                variant="primary"
                className="w-full"
                disabled={creatingUser || !newUsername.trim()}
              >
                <Plus className="w-3.5 h-3.5" />
                {creatingUser ? "Creating..." : "Create Account"}
              </Button>
            </form>
          </Panel>
        </div>
      </div>

      {/* Authentication Policy + MCP & Web IP Allowlists */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
        {/* MCP Server IP Whitelist */}
        <Panel>
          <PanelHeader
            title="MCP Server IP Allowlist & Token Policy"
            subtitle="Restricts /mcp, /mcp/sse, and /mcp/info to approved CIDR subnets"
            icon={<Network className="w-4 h-4" />}
          />
          <div className="p-4 space-y-3.5">
            <label className="flex items-center justify-between gap-2 text-xs text-ink-1 cursor-pointer">
              <span>Enforce IP Whitelist on MCP Endpoints</span>
              <input
                type="checkbox"
                checked={mcpIpEnabled}
                onChange={(e) => setMcpIpEnabled(e.target.checked)}
                className="accent-signal"
              />
            </label>
            <label className="flex items-center justify-between gap-2 text-xs text-ink-1 cursor-pointer">
              <span>Require Bearer Token (mcp.token) for Remote MCP</span>
              <input
                type="checkbox"
                checked={mcpReqToken}
                onChange={(e) => setMcpReqToken(e.target.checked)}
                className="accent-signal"
              />
            </label>

            <div className="pt-2 border-t border-line space-y-2">
              <div className="flex items-center justify-between">
                <span className="text-[11px] font-mono uppercase text-ink-3">
                  Allowed MCP CIDRs ({mcpCidrs.length})
                </span>
                {cfg && (
                  <button
                    type="button"
                    onClick={() =>
                      addCidr(`${cfg.client_ip}/32`, mcpCidrs, setMcpCidrs, () => {})
                    }
                    className="text-[11px] font-mono text-signal hover:underline"
                  >
                    + Add my IP ({cfg.client_ip})
                  </button>
                )}
              </div>
              <div className="flex flex-wrap gap-1.5">
                {mcpCidrs.map((c) => (
                  <span
                    key={c}
                    className="inline-flex items-center gap-1.5 px-2 py-1 rounded bg-well border border-line-strong text-xs font-mono text-ink-1"
                  >
                    {c}
                    <button
                      type="button"
                      onClick={() => setMcpCidrs(mcpCidrs.filter((x) => x !== c))}
                      className="text-ink-3 hover:text-crit-fg"
                    >
                      <X className="w-3 h-3" />
                    </button>
                  </span>
                ))}
              </div>
              <div className="flex gap-2">
                <input
                  type="text"
                  value={newMcpCidr}
                  onChange={(e) => setNewMcpCidr(e.target.value)}
                  placeholder="e.g. 192.168.8.0/24 or 10.99.1.2/32"
                  className="flex-1 bg-well border border-line-strong rounded px-2.5 py-1.5 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
                />
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() =>
                    addCidr(newMcpCidr, mcpCidrs, setMcpCidrs, () => setNewMcpCidr(""))
                  }
                >
                  <Plus className="w-3.5 h-3.5" />
                  Add
                </Button>
              </div>
            </div>
          </div>
        </Panel>

        {/* Portal Auth & Web IP Whitelist */}
        <Panel>
          <PanelHeader
            title="Web Portal Auth & IP Allowlist"
            subtitle="FreeBSD /etc/master.passwd integration & optional Web/API IP filter"
            icon={<ShieldCheck className="w-4 h-4" />}
          />
          <div className="p-4 space-y-3.5">
            <label className="flex items-center justify-between gap-2 text-xs text-ink-1 cursor-pointer">
              <span>Require Login for Web Portal & REST API</span>
              <input
                type="checkbox"
                checked={authEnabled}
                onChange={(e) => setAuthEnabled(e.target.checked)}
                className="accent-signal"
              />
            </label>
            <label className="flex items-center justify-between gap-2 text-xs text-ink-1 cursor-pointer">
              <span>Allow FreeBSD Local Password File (/etc/master.passwd)</span>
              <input
                type="checkbox"
                checked={allowBsd}
                onChange={(e) => setAllowBsd(e.target.checked)}
                className="accent-signal"
              />
            </label>
            <label className="flex items-center justify-between gap-2 text-xs text-ink-1 cursor-pointer">
              <span>FreeBSD wheel Group Members Sign In as Admin</span>
              <input
                type="checkbox"
                checked={bsdWheelAdmin}
                disabled={!allowBsd}
                onChange={(e) => setBsdWheelAdmin(e.target.checked)}
                className="accent-signal"
              />
            </label>
            <div className="flex items-center justify-between gap-2 text-xs text-ink-1">
              <span>Session Timeout (hours)</span>
              <input
                type="number"
                min={1}
                max={720}
                value={ttlHours}
                onChange={(e) => setTtlHours(Number(e.target.value) || 24)}
                className="w-20 bg-well border border-line-strong rounded px-2 py-1 text-xs font-mono text-ink-1 text-right"
              />
            </div>

            <div className="pt-2 border-t border-line space-y-2">
              <label className="flex items-center justify-between gap-2 text-xs text-ink-1 cursor-pointer">
                <span>Enforce IP Whitelist on Web Portal / API (loopback always allowed)</span>
                <input
                  type="checkbox"
                  checked={webIpEnabled}
                  onChange={(e) => setWebIpEnabled(e.target.checked)}
                  className="accent-signal"
                />
              </label>
              <div className="flex flex-wrap gap-1.5">
                {webCidrs.map((c) => (
                  <span
                    key={c}
                    className="inline-flex items-center gap-1.5 px-2 py-1 rounded bg-well border border-line-strong text-xs font-mono text-ink-1"
                  >
                    {c}
                    <button
                      type="button"
                      onClick={() => setWebCidrs(webCidrs.filter((x) => x !== c))}
                      className="text-ink-3 hover:text-crit-fg"
                    >
                      <X className="w-3 h-3" />
                    </button>
                  </span>
                ))}
              </div>
              <div className="flex gap-2">
                <input
                  type="text"
                  value={newWebCidr}
                  onChange={(e) => setNewWebCidr(e.target.value)}
                  placeholder="Add Web/API CIDR..."
                  className="flex-1 bg-well border border-line-strong rounded px-2.5 py-1.5 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
                />
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() =>
                    addCidr(newWebCidr, webCidrs, setWebCidrs, () => setNewWebCidr(""))
                  }
                >
                  <Plus className="w-3.5 h-3.5" />
                  Add
                </Button>
              </div>
            </div>
          </div>
        </Panel>
      </div>

      {/* Active Sessions */}
      <Panel>
        <PanelHeader
          title="Active Portal Sessions"
          subtitle="Signed-in browser and API sessions"
          icon={<KeyRound className="w-4 h-4" />}
          action={
            <Button size="xs" variant="danger" onClick={() => void handleRevokeSessions()}>
              <LogOut className="w-3 h-3" />
              Revoke Other Sessions
            </Button>
          }
        />
        <div className="p-4">
          {!cfg || cfg.active_sessions.length === 0 ? (
            <div className="text-xs text-ink-3 font-mono">No active cookie sessions.</div>
          ) : (
            <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-2.5">
              {cfg.active_sessions.map((s) => (
                <div
                  key={s.token_id}
                  className="p-3 rounded bg-well border border-line flex items-center justify-between gap-2"
                >
                  <div className="min-w-0">
                    <div className="text-xs font-mono font-semibold text-ink-1 truncate">
                      {s.username}
                    </div>
                    <div className="text-[11px] font-mono text-ink-3">
                      {s.client_ip} · {s.token_id}
                    </div>
                  </div>
                  <Badge tone={ROLE_LABELS[s.role].tone}>
                    {s.role.replace("_", "/")}
                  </Badge>
                </div>
              ))}
            </div>
          )}
        </div>
      </Panel>
    </div>
  );
}
