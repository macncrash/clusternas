import { useState } from "react";
import { KeyRound, Lock, Server, ShieldCheck } from "lucide-react";
import type { AuthStatus } from "../types/api";
import { api } from "../lib/api";
import { Badge, Button } from "./ui";

export function LoginGate({
  status,
  onAuthenticated,
}: {
  status: AuthStatus;
  onAuthenticated: () => Promise<void>;
}) {
  const [username, setUsername] = useState(status.needs_setup ? "admin" : "");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (status.needs_setup && password !== confirm) {
      setError("Passwords do not match");
      return;
    }
    setBusy(true);
    try {
      if (status.needs_setup) {
        await api.setupAdmin(username, password);
      } else {
        await api.login(username, password);
      }
      await onAuthenticated();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="min-h-screen bg-canvas text-ink-1 flex items-center justify-center p-6">
      <div className="w-full max-w-md cn-panel rounded overflow-hidden shadow-xl">
        {/* Anodized Gunmetal Bezel Header */}
        <div className="bg-rail text-[#f2f2ee] px-6 py-5 border-b border-rail-border flex items-center justify-between">
          <div className="flex items-center gap-3">
            <div className="w-8 h-8 rounded bg-signal flex items-center justify-center shadow-sm">
              <Server className="w-4 h-4 text-white" />
            </div>
            <div>
              <div className="text-sm font-semibold tracking-tight leading-none">
                ClusterNAS
              </div>
              <div className="text-[10px] font-mono text-[#9ca0a7] uppercase tracking-wider mt-1">
                FreeBSD · OpenZFS Console
              </div>
            </div>
          </div>
          <Badge tone="cyan" className="border-signal/60">
            <Lock className="w-3 h-3" />
            {status.needs_setup ? "INIT" : "RBAC"}
          </Badge>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="p-6 space-y-4">
          <div>
            <h1 className="text-base font-semibold text-ink-1 tracking-tight">
              {status.needs_setup
                ? "Initialize Administrator Account"
                : "Sign in to ClusterNAS"}
            </h1>
            <p className="text-xs text-ink-3 mt-1">
              {status.needs_setup
                ? "Create the first Admin account to protect this FreeBSD NAS console."
                : status.allow_bsd_system_auth
                ? "Use a ClusterNAS account or a local FreeBSD system account (/etc/master.passwd)."
                : "Authenticate with your ClusterNAS account credentials."}
            </p>
          </div>

          {error && (
            <div className="px-3 py-2 rounded bg-crit-bg border border-crit-border text-crit-fg text-xs font-mono">
              {error}
            </div>
          )}

          <div className="space-y-1.5">
            <label className="block text-[11px] font-mono uppercase tracking-wider text-ink-3">
              Username
            </label>
            <input
              type="text"
              autoFocus
              required
              autoComplete="username"
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder={status.allow_bsd_system_auth ? "admin or user1" : "admin"}
              className="w-full bg-well border border-line-strong rounded px-3 py-2 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
            />
          </div>

          <div className="space-y-1.5">
            <label className="block text-[11px] font-mono uppercase tracking-wider text-ink-3">
              Password
            </label>
            <input
              type="password"
              required
              autoComplete={status.needs_setup ? "new-password" : "current-password"}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              placeholder="••••••••••••"
              className="w-full bg-well border border-line-strong rounded px-3 py-2 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
            />
          </div>

          {status.needs_setup && (
            <div className="space-y-1.5">
              <label className="block text-[11px] font-mono uppercase tracking-wider text-ink-3">
                Confirm Password
              </label>
              <input
                type="password"
                required
                autoComplete="new-password"
                value={confirm}
                onChange={(e) => setConfirm(e.target.value)}
                placeholder="Repeat password (min 8 chars)"
                className="w-full bg-well border border-line-strong rounded px-3 py-2 text-xs font-mono text-ink-1 focus:outline-none focus:border-signal"
              />
            </div>
          )}

          <Button
            type="submit"
            variant="primary"
            size="md"
            disabled={busy}
            className="w-full"
          >
            <KeyRound className="w-3.5 h-3.5" />
            {busy
              ? "Verifying..."
              : status.needs_setup
              ? "Create Admin Account & Sign In"
              : "Sign In"}
          </Button>

          <div className="pt-3 border-t border-line flex items-center justify-between text-[11px] font-mono text-ink-3">
            <span className="flex items-center gap-1.5">
              <ShieldCheck className="w-3.5 h-3.5 text-ok-fg" />
              Client IP: {status.client_ip}
            </span>
            <span>
              {status.allow_bsd_system_auth ? "BSD + Vault Auth" : "Vault Auth"}
            </span>
          </div>
        </form>
      </div>
    </div>
  );
}
