import { useState } from "react";
import {
  AlertTriangle,
  Bell,
  CheckCircle2,
  Download,
  FileJson,
  Lock,
  RefreshCw,
  ShieldCheck,
  Upload,
} from "lucide-react";
import type { Alert, BackupBundle, ConfigRestoreResponse } from "../types/api";
import { api } from "../lib/api";
import { downloadTextFile, formatRelativeTime } from "../lib/format";
import {
  Badge,
  Button,
  EmptyState,
  Panel,
  PanelHeader,
} from "../components/ui";

export function SystemBackupsPage({
  alerts,
  hostname,
  onAckAlert,
  onRefreshGlobal,
  onNotify,
}: {
  alerts: Alert[];
  hostname: string;
  onAckAlert: (id: string) => Promise<void>;
  onRefreshGlobal: () => Promise<void>;
  onNotify: (
    tone: "info" | "success" | "warning" | "error",
    title: string,
    detail?: string
  ) => void;
}) {
  const [exportPass, setExportPass] = useState("");
  const [exporting, setExporting] = useState(false);

  const [restoreText, setRestoreText] = useState("");
  const [restorePass, setRestorePass] = useState("");
  const [restoreResult, setRestoreResult] =
    useState<ConfigRestoreResponse | null>(null);
  const [restoring, setRestoring] = useState(false);

  const [showAcked, setShowAcked] = useState(false);

  const visibleAlerts = showAcked
    ? alerts
    : alerts.filter((a) => !a.acknowledged);

  const handleExport = async (format: "redacted_json" | "encrypted_full") => {
    if (format === "encrypted_full" && exportPass.length < 8) {
      onNotify(
        "warning",
        "Passphrase too short",
        "Encrypted backups require at least 8 characters."
      );
      return;
    }
    setExporting(true);
    try {
      const bundle = await api.exportConfig(
        format,
        format === "encrypted_full" ? exportPass : undefined
      );
      const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-");
      const ext = format === "encrypted_full" ? "cnas.enc" : "json";
      const fname = `${hostname || "clusternas"}-config-${stamp}.${ext}`;
      downloadTextFile(fname, JSON.stringify(bundle, null, 2));
      onNotify(
        "success",
        `Exported ${format === "encrypted_full" ? "encrypted" : "redacted"} config`,
        fname
      );
      if (format === "encrypted_full") setExportPass("");
    } catch (e) {
      onNotify("error", "Config export failed", String(e));
    } finally {
      setExporting(false);
    }
  };

  const handleFilePick = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    const text = await file.text();
    setRestoreText(text);
    setRestoreResult(null);
  };

  const handleRestore = async (dryRun: boolean) => {
    if (!restoreText.trim()) {
      onNotify("warning", "Select or paste a ClusterNAS backup bundle first");
      return;
    }
    let parsed: BackupBundle;
    try {
      parsed = JSON.parse(restoreText) as BackupBundle;
    } catch (e) {
      onNotify("error", "Invalid JSON backup file", String(e));
      return;
    }
    setRestoring(true);
    try {
      const res = await api.restoreConfig(
        parsed,
        dryRun,
        restorePass || undefined
      );
      setRestoreResult(res);
      if (dryRun) {
        onNotify(
          "info",
          "Dry-run diff generated",
          `${res.diff_summary.length} changes detected`
        );
      } else {
        onNotify("success", "Configuration restored and saved");
        await onRefreshGlobal();
      }
    } catch (e) {
      onNotify("error", "Restore failed", String(e));
    } finally {
      setRestoring(false);
    }
  };

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-lg font-semibold text-slate-100 tracking-tight">
          System Alerts & Configuration Backup
        </h1>
        <p className="text-xs text-slate-400">
          Real-time NAS alert management plus versioned redacted & Argon2id + AES-256-GCM encrypted config export/restore
        </p>
      </div>

      {/* Config Backup & Restore */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
        <Panel>
          <PanelHeader
            title="Export Configuration Backup"
            subtitle="Redacted JSON (git-safe) or AES-256-GCM encrypted full bundle (.cnas.enc)"
            icon={<Download className="w-4 h-4 text-cyan-400" />}
          />
          <div className="p-4 space-y-4">
            <div className="p-3 rounded bg-[#0a0f17] border border-[#1b2432] flex items-center justify-between gap-3">
              <div>
                <div className="text-xs font-medium text-slate-100 flex items-center gap-1.5">
                  <FileJson className="w-3.5 h-3.5 text-cyan-400" />
                  Redacted JSON Config
                </div>
                <div className="text-[11px] text-slate-400 mt-0.5">
                  Strips RustFS secret keys, WebDAV hashes, and API tokens. Safe for GitHub / version control.
                </div>
              </div>
              <Button
                variant="secondary"
                size="sm"
                disabled={exporting}
                onClick={() => void handleExport("redacted_json")}
              >
                <Download className="w-3.5 h-3.5 mr-1" />
                Export JSON
              </Button>
            </div>

            <div className="p-3 rounded bg-[#0a0f17] border border-[#1b2432] space-y-2.5">
              <div className="text-xs font-medium text-slate-100 flex items-center gap-1.5">
                <Lock className="w-3.5 h-3.5 text-emerald-400" />
                Full Encrypted Bundle (.cnas.enc)
              </div>
              <div className="text-[11px] text-slate-400">
                Includes full shares, RustFS keys, alert rules, and agent settings encrypted with Argon2id + AES-256-GCM.
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <input
                  type="password"
                  value={exportPass}
                  onChange={(e) => setExportPass(e.target.value)}
                  placeholder="Backup passphrase (min 8 chars)"
                  className="flex-1 min-w-[200px] bg-[#080b10] border border-[#223044] rounded px-2.5 py-1.5 text-xs text-slate-100 focus:outline-none focus:border-emerald-500"
                />
                <Button
                  variant="primary"
                  size="sm"
                  disabled={exporting || exportPass.length < 8}
                  onClick={() => void handleExport("encrypted_full")}
                >
                  <ShieldCheck className="w-3.5 h-3.5 mr-1" />
                  Export .cnas.enc
                </Button>
              </div>
            </div>
          </div>
        </Panel>

        <Panel>
          <PanelHeader
            title="Restore Configuration"
            subtitle="Dry-run diff preview before applying to this NAS"
            icon={<Upload className="w-4 h-4 text-amber-400" />}
          />
          <div className="p-4 space-y-3">
            <div className="flex items-center gap-2">
              <label className="cursor-pointer inline-flex items-center gap-1.5 px-3 py-1.5 rounded text-xs bg-[#131b27] hover:bg-[#1a2536] border border-[#223044] text-slate-200">
                <Upload className="w-3.5 h-3.5 text-cyan-400" />
                Load .json / .cnas.enc
                <input
                  type="file"
                  accept=".json,.enc,.cnas.enc"
                  onChange={(e) => void handleFilePick(e)}
                  className="hidden"
                />
              </label>
              <input
                type="password"
                value={restorePass}
                onChange={(e) => setRestorePass(e.target.value)}
                placeholder="Passphrase (if encrypted)"
                className="flex-1 bg-[#080b10] border border-[#223044] rounded px-2.5 py-1.5 text-xs text-slate-100 focus:outline-none focus:border-cyan-500"
              />
            </div>

            <textarea
              rows={5}
              value={restoreText}
              onChange={(e) => setRestoreText(e.target.value)}
              placeholder="Paste BackupBundle JSON here or upload a file above..."
              className="w-full bg-[#080b10] border border-[#223044] rounded p-2.5 text-[11px] font-mono text-slate-300 focus:outline-none focus:border-cyan-500"
            />

            <div className="flex items-center gap-2">
              <Button
                variant="secondary"
                size="sm"
                disabled={restoring || !restoreText.trim()}
                onClick={() => void handleRestore(true)}
              >
                <RefreshCw className="w-3.5 h-3.5 mr-1" />
                Dry-Run Diff
              </Button>
              <Button
                variant="primary"
                size="sm"
                disabled={restoring || !restoreText.trim()}
                onClick={() => void handleRestore(false)}
              >
                <CheckCircle2 className="w-3.5 h-3.5 mr-1" />
                Apply Restore
              </Button>
            </div>

            {restoreResult && (
              <div className="p-2.5 rounded bg-[#0a0f17] border border-[#223044] space-y-1">
                <div className="text-[11px] font-mono text-cyan-300">
                  {restoreResult.applied
                    ? "Applied changes:"
                    : "Dry-run preview:"}
                </div>
                {restoreResult.diff_summary.length === 0 ? (
                  <div className="text-xs text-slate-400">
                    Configuration matches active settings (no changes).
                  </div>
                ) : (
                  <ul className="list-disc pl-4 space-y-0.5 text-[11px] font-mono text-slate-300">
                    {restoreResult.diff_summary.map((line, idx) => (
                      <li key={idx}>{line}</li>
                    ))}
                  </ul>
                )}
              </div>
            )}
          </div>
        </Panel>
      </div>

      {/* Alert Feed */}
      <Panel>
        <PanelHeader
          title="System Alerts"
          subtitle="Published in real time to Web UI SSE and MCP resource subscribers"
          icon={<Bell className="w-4 h-4 text-amber-400" />}
          action={
            <label className="flex items-center gap-1.5 text-xs text-slate-400 cursor-pointer">
              <input
                type="checkbox"
                checked={showAcked}
                onChange={(e) => setShowAcked(e.target.checked)}
                className="rounded border-slate-600 bg-[#080b10]"
              />
              Show acknowledged
            </label>
          }
        />
        <div className="p-4">
          {visibleAlerts.length === 0 ? (
            <EmptyState
              icon={<CheckCircle2 className="w-6 h-6 text-emerald-400" />}
              title="All clear"
              description="No unacknowledged alerts across ZFS pools, SMART drives, protocols, or Hardware Key Vault."
            />
          ) : (
            <div className="space-y-2">
              {visibleAlerts.map((a) => (
                <div
                  key={a.id}
                  className="flex flex-wrap items-center justify-between gap-3 px-3.5 py-2.5 rounded bg-[#0a0f17] border border-[#1b2432]"
                >
                  <div className="flex items-start gap-2.5 min-w-0 flex-1">
                    <AlertTriangle
                      className={`w-4 h-4 shrink-0 mt-0.5 ${
                        a.severity === "critical"
                          ? "text-rose-400"
                          : a.severity === "warning"
                          ? "text-amber-400"
                          : "text-cyan-400"
                      }`}
                    />
                    <div className="min-w-0">
                      <div className="flex items-center gap-2 flex-wrap">
                        <Badge
                          tone={
                            a.severity === "critical"
                              ? "rose"
                              : a.severity === "warning"
                              ? "amber"
                              : "cyan"
                          }
                        >
                          {a.severity.toUpperCase()}
                        </Badge>
                        <span className="text-xs font-medium text-slate-100">
                          {a.title}
                        </span>
                        <span className="text-[10px] font-mono text-slate-500">
                          {a.source} · {formatRelativeTime(a.updated_at)}
                        </span>
                      </div>
                      <div className="text-xs text-slate-400 mt-0.5">
                        {a.message}
                      </div>
                    </div>
                  </div>
                  {!a.acknowledged && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => void onAckAlert(a.id)}
                    >
                      Acknowledge
                    </Button>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      </Panel>
    </div>
  );
}
