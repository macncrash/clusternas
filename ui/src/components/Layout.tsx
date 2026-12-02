import React from "react";
import {
  Activity,
  Bell,
  Bot,
  HardDrive,
  KeyRound,
  Lock,
  Radio,
  RefreshCw,
  Server,
  Settings,
  Share2,
  ShieldCheck,
  Unlock,
} from "lucide-react";
import type {
  Alert,
  HardwareTokenStatus,
  NavTab,
  ProtocolStatus,
  SystemTelemetry,
} from "../types/api";
import { formatUptime } from "../lib/format";
import { Badge } from "./ui";

const NAV_ITEMS: { id: NavTab; label: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: "overview", label: "Overview", icon: Activity },
  { id: "storage", label: "Storage", icon: HardDrive },
  { id: "sharing", label: "Sharing", icon: Share2 },
  { id: "keyvault", label: "Key Vault", icon: KeyRound },
  { id: "agent", label: "Agent & MCP", icon: Bot },
  { id: "system", label: "System & Backups", icon: Settings },
];

export function Layout({
  activeTab,
  onSelectTab,
  telemetry,
  protocols,
  keyvault,
  alerts,
  sseConnected,
  refreshing,
  onRefresh,
  children,
}: {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  telemetry: SystemTelemetry | null;
  protocols: ProtocolStatus | null;
  keyvault: HardwareTokenStatus | null;
  alerts: Alert[];
  sseConnected: boolean;
  refreshing: boolean;
  onRefresh: () => void;
  children: React.ReactNode;
}) {
  const unackAlerts = alerts.filter((a) => !a.acknowledged);
  const critCount = unackAlerts.filter((a) => a.severity === "critical").length;

  return (
    <div className="min-h-screen flex bg-[#080b10] text-slate-200">
      {/* Persistent Left Sidebar */}
      <aside className="w-56 shrink-0 bg-[#0b0f17] border-r border-[#1b2432] flex flex-col justify-between sticky top-0 h-screen">
        <div>
          {/* Brand Header */}
          <div className="h-14 px-4 flex items-center gap-2.5 border-b border-[#1b2432]">
            <div className="w-7 h-7 rounded bg-cyan-500/15 border border-cyan-500/40 flex items-center justify-center shrink-0">
              <Server className="w-4 h-4 text-cyan-400" />
            </div>
            <div className="min-w-0">
              <div className="text-sm font-semibold tracking-tight text-slate-100 leading-none">
                ClusterNAS
              </div>
              <div className="text-[10px] font-mono text-slate-500 uppercase tracking-wider mt-1">
                FreeBSD · OpenZFS
              </div>
            </div>
          </div>

          {/* Navigation */}
          <nav className="p-2.5 space-y-1">
            {NAV_ITEMS.map((item) => {
              const Icon = item.icon;
              const active = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  onClick={() => onSelectTab(item.id)}
                  className={`w-full flex items-center justify-between px-3 py-2 rounded text-xs font-medium transition-colors ${
                    active
                      ? "bg-cyan-500/12 text-cyan-200 border border-cyan-500/30"
                      : "text-slate-400 hover:text-slate-100 hover:bg-[#131a26] border border-transparent"
                  }`}
                >
                  <span className="flex items-center gap-2.5">
                    <Icon
                      className={`w-4 h-4 ${
                        active ? "text-cyan-400" : "text-slate-500"
                      }`}
                    />
                    {item.label}
                  </span>
                  {item.id === "system" && unackAlerts.length > 0 && (
                    <span
                      className={`px-1.5 py-0.5 text-[10px] font-mono rounded ${
                        critCount > 0
                          ? "bg-rose-500/20 text-rose-300 border border-rose-500/40"
                          : "bg-amber-500/20 text-amber-300 border border-amber-500/40"
                      }`}
                    >
                      {unackAlerts.length}
                    </span>
                  )}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Bottom Node Footer */}
        <div className="p-3 border-t border-[#1b2432] space-y-2 text-[11px] font-mono">
          <div className="flex items-center justify-between text-slate-400">
            <span className="flex items-center gap-1.5">
              <Radio
                className={`w-3 h-3 ${
                  sseConnected ? "text-emerald-400" : "text-amber-400"
                }`}
              />
              SSE Stream
            </span>
            <span className={sseConnected ? "text-emerald-400" : "text-amber-400"}>
              {sseConnected ? "LIVE" : "POLL"}
            </span>
          </div>
          <div className="flex items-center justify-between text-slate-500">
            <span className="flex items-center gap-1.5">
              <ShieldCheck className="w-3 h-3 text-cyan-400/70" />
              Policy
            </span>
            <span className="text-slate-400">ZERO-LEGACY</span>
          </div>
          {telemetry?.os_version && (
            <div className="text-[10px] text-slate-500 truncate pt-1 border-t border-[#1b2432]/70">
              {telemetry.os_version}
            </div>
          )}
        </div>
      </aside>

      {/* Main Content Area */}
      <div className="flex-1 min-w-0 flex flex-col">
        {/* Sleek Top Status Bar */}
        <header className="h-14 px-5 bg-[#0b0f17]/95 backdrop-blur border-b border-[#1b2432] sticky top-0 z-30 flex items-center justify-between gap-4">
          {/* Hostname + Uptime */}
          <div className="flex items-center gap-4 min-w-0">
            <div className="flex items-center gap-2 min-w-0">
              <span className="w-2 h-2 rounded-full bg-emerald-400 shrink-0" />
              <span className="font-mono text-xs font-semibold text-slate-100 truncate">
                {telemetry?.hostname ?? "clusternas"}
              </span>
            </div>
            <div className="hidden sm:flex items-center gap-1.5 text-[11px] font-mono text-slate-400 tabular-nums border-l border-[#1b2432] pl-4">
              <span className="text-slate-500">UPTIME</span>
              <span className="text-slate-200">
                {telemetry ? formatUptime(telemetry.uptime_seconds) : "—"}
              </span>
            </div>
            {telemetry && (
              <div className="hidden xl:flex items-center gap-1.5 text-[11px] font-mono text-slate-400 tabular-nums border-l border-[#1b2432] pl-4">
                <span className="text-slate-500">LOAD</span>
                <span className="text-slate-200">
                  {telemetry.load_avg.map((n) => n.toFixed(2)).join(" ")}
                </span>
              </div>
            )}
          </div>

          {/* Right Status Pills */}
          <div className="flex items-center gap-2 shrink-0 flex-wrap justify-end">
            {/* Hardware Token Lock Pill */}
            <button
              onClick={() => onSelectTab("keyvault")}
              className="focus:outline-none"
              title="Open Hardware Token Key Vault"
            >
              {keyvault?.vault_unlocked ? (
                <Badge tone="emerald" className="cursor-pointer hover:brightness-110">
                  <Unlock className="w-3 h-3" />
                  VAULT UNLOCKED
                </Badge>
              ) : (
                <Badge tone="amber" className="cursor-pointer hover:brightness-110">
                  <Lock className="w-3 h-3" />
                  VAULT LOCKED
                </Badge>
              )}
            </button>

            {/* Protocol Posture Badges */}
            <div className="hidden md:flex items-center gap-1.5 pl-2 border-l border-[#1b2432]">
              <Badge
                tone={protocols?.rustfs.running ? "cyan" : "neutral"}
                dot
              >
                S3
              </Badge>
              <Badge
                tone={protocols?.webdav.running ? "cyan" : "neutral"}
                dot
              >
                WebDAV
              </Badge>
              <Badge tone={protocols?.smb_disabled ?? true ? "emerald" : "rose"}>
                {protocols?.smb_disabled ?? true ? "SMB OFF" : "SMB ON"}
              </Badge>
              <Badge tone={protocols?.nfs_disabled ?? true ? "emerald" : "rose"}>
                {protocols?.nfs_disabled ?? true ? "NFS OFF" : "NFS ON"}
              </Badge>
            </div>

            {/* Live Unacknowledged Alert Counter */}
            <button
              onClick={() => onSelectTab("system")}
              className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded text-[11px] font-mono border transition-colors ${
                critCount > 0
                  ? "bg-rose-500/15 border-rose-500/40 text-rose-200"
                  : unackAlerts.length > 0
                  ? "bg-amber-500/15 border-amber-500/40 text-amber-200"
                  : "bg-[#131a26] border-[#1b2432] text-slate-400 hover:text-slate-200"
              }`}
              title="View active alerts"
            >
              <Bell className="w-3.5 h-3.5" />
              <span className="tabular-nums">{unackAlerts.length}</span>
            </button>

            {/* Manual Refresh */}
            <button
              onClick={onRefresh}
              disabled={refreshing}
              className="p-1.5 rounded bg-[#131a26] hover:bg-[#1a2333] border border-[#1b2432] text-slate-400 hover:text-cyan-300 transition-colors disabled:opacity-50"
              title="Refresh telemetry and state"
            >
              <RefreshCw
                className={`w-3.5 h-3.5 ${refreshing ? "animate-spin text-cyan-400" : ""}`}
              />
            </button>
          </div>
        </header>

        {/* Page Container */}
        <main className="flex-1 p-5 max-w-[1600px] w-full mx-auto">
          {children}
        </main>
      </div>
    </div>
  );
}
