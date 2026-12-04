import React, { useEffect, useState } from "react";
import {
  Activity,
  Bell,
  Bot,
  Contrast,
  GitBranch,
  HardDrive,
  KeyRound,
  Lock,
  LogOut,
  Package,
  Radio,
  RefreshCw,
  Server,
  Settings,
  Share2,
  ShieldCheck,
  Unlock,
  Users,
} from "lucide-react";
import type {
  Alert,
  AuthUser,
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
  { id: "apps", label: "App Store", icon: Package },
  { id: "forge", label: "Git Forge", icon: GitBranch },
  { id: "keyvault", label: "Key Vault", icon: KeyRound },
  { id: "agent", label: "Agent & MCP", icon: Bot },
  { id: "access", label: "Users & Access", icon: Users },
  { id: "system", label: "System & Backups", icon: Settings },
];

type ThemeMode = "titanium" | "charcoal";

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
  currentUser,
  onLogout,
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
  currentUser: AuthUser | null;
  onLogout: () => void;
  children: React.ReactNode;
}) {
  const [theme, setTheme] = useState<ThemeMode>(() => {
    const saved = window.localStorage.getItem("clusternas-theme");
    return saved === "charcoal" ? "charcoal" : "titanium";
  });

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    window.localStorage.setItem("clusternas-theme", theme);
  }, [theme]);

  const unackAlerts = alerts.filter((a) => !a.acknowledged);
  const critCount = unackAlerts.filter((a) => a.severity === "critical").length;

  return (
    <div className="min-h-screen flex bg-canvas text-ink-1">
      {/* Anodized Gunmetal Rack Rail Sidebar */}
      <aside className="w-56 shrink-0 bg-rail text-[#e4e5e0] border-r border-rail-border flex flex-col justify-between sticky top-0 h-screen">
        <div>
          {/* Brand Header */}
          <div className="h-14 px-4 flex items-center gap-2.5 border-b border-rail-border">
            <div className="w-7 h-7 rounded bg-signal flex items-center justify-center shrink-0 shadow-sm">
              <Server className="w-4 h-4 text-white" />
            </div>
            <div className="min-w-0">
              <div className="text-sm font-semibold tracking-tight text-[#f4f4f0] leading-none">
                ClusterNAS
              </div>
              <div className="text-[10px] font-mono text-[#9ca0a7] uppercase tracking-wider mt-1">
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
                  className={`relative w-full flex items-center justify-between px-3 py-2 rounded text-xs font-medium transition-colors ${
                    active
                      ? "bg-rail-hover text-white"
                      : "text-[#aeb2b8] hover:text-white hover:bg-rail-hover/60"
                  }`}
                >
                  {active && (
                    <span className="absolute left-0 top-1.5 bottom-1.5 w-[3px] rounded-r bg-signal" />
                  )}
                  <span className="flex items-center gap-2.5">
                    <Icon
                      className={`w-4 h-4 ${
                        active ? "text-signal" : "text-[#848992]"
                      }`}
                    />
                    {item.label}
                  </span>
                  {item.id === "system" && unackAlerts.length > 0 && (
                    <span
                      className={`px-1.5 py-0.5 text-[10px] font-mono rounded ${
                        critCount > 0
                          ? "bg-crit-bg text-crit-fg border border-crit-border"
                          : "bg-warn-bg text-warn-fg border border-warn-border"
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
        <div className="p-3 border-t border-rail-border space-y-2.5 text-[11px] font-mono">
          <button
            onClick={() =>
              setTheme((t) => (t === "titanium" ? "charcoal" : "titanium"))
            }
            className="w-full flex items-center justify-between px-2.5 py-1.5 rounded bg-rail-hover hover:brightness-110 border border-rail-border text-[#d6d8d2] transition-all"
            title="Switch between Titanium Gray and Charcoal Matte gray"
          >
            <span className="flex items-center gap-1.5">
              <Contrast className="w-3.5 h-3.5 text-signal" />
              Surface
            </span>
            <span className="text-[10px] uppercase tracking-wider text-[#9fa4ac]">
              {theme === "titanium" ? "Titanium" : "Charcoal"}
            </span>
          </button>

          <div className="flex items-center justify-between text-[#a7acb4]">
            <span className="flex items-center gap-1.5">
              <Radio
                className={`w-3 h-3 ${
                  sseConnected ? "text-[#4ec986]" : "text-[#e3a844]"
                }`}
              />
              SSE Stream
            </span>
            <span className={sseConnected ? "text-[#4ec986]" : "text-[#e3a844]"}>
              {sseConnected ? "LIVE" : "POLL"}
            </span>
          </div>
          <div className="flex items-center justify-between text-[#8c9199]">
            <span className="flex items-center gap-1.5">
              <ShieldCheck className="w-3 h-3 text-signal" />
              Policy
            </span>
            <span className="text-[#c8ccd2]">ZERO-LEGACY</span>
          </div>
          {telemetry?.os_version && (
            <div className="text-[10px] text-[#7c8189] truncate pt-1.5 border-t border-rail-border">
              FreeBSD {telemetry.os_version}
            </div>
          )}
        </div>
      </aside>

      {/* Main Content Area */}
      <div className="flex-1 min-w-0 flex flex-col">
        {/* Machined Titanium Top Status Bar */}
        <header className="h-14 px-5 bg-surface/95 backdrop-blur border-b border-line sticky top-0 z-30 flex items-center justify-between gap-4">
          {/* Hostname + Uptime */}
          <div className="flex items-center gap-4 min-w-0">
            <div className="flex items-center gap-2 min-w-0">
              <span className="w-2 h-2 rounded-full bg-ok-fg shrink-0" />
              <span className="font-mono text-xs font-semibold text-ink-1 truncate">
                {telemetry?.hostname ?? "clusternas"}
              </span>
            </div>
            <div className="hidden sm:flex items-center gap-1.5 text-[11px] font-mono text-ink-3 tabular-nums border-l border-line pl-4">
              <span>UPTIME</span>
              <span className="text-ink-1 font-medium">
                {telemetry ? formatUptime(telemetry.uptime_seconds) : "—"}
              </span>
            </div>
            {telemetry && (
              <div className="hidden xl:flex items-center gap-1.5 text-[11px] font-mono text-ink-3 tabular-nums border-l border-line pl-4">
                <span>LOAD</span>
                <span className="text-ink-1 font-medium">
                  {telemetry.load_avg.map((n) => n.toFixed(2)).join(" ")}
                </span>
              </div>
            )}
          </div>

          {/* Right Status Pills */}
          <div className="flex items-center gap-2 shrink-0 flex-wrap justify-end">
            <button
              onClick={() => onSelectTab("keyvault")}
              className="focus:outline-none"
              title="Open Hardware Token Key Vault"
            >
              {keyvault?.vault_unlocked ? (
                <Badge tone="emerald" className="cursor-pointer hover:brightness-95">
                  <Unlock className="w-3 h-3" />
                  VAULT UNLOCKED
                </Badge>
              ) : (
                <Badge tone="amber" className="cursor-pointer hover:brightness-95">
                  <Lock className="w-3 h-3" />
                  VAULT LOCKED
                </Badge>
              )}
            </button>

            <div className="hidden md:flex items-center gap-1.5 pl-2 border-l border-line">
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

            <button
              onClick={() => onSelectTab("system")}
              className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded text-[11px] font-mono border transition-colors ${
                critCount > 0
                  ? "bg-crit-bg border-crit-border text-crit-fg"
                  : unackAlerts.length > 0
                  ? "bg-warn-bg border-warn-border text-warn-fg"
                  : "bg-well border-line text-ink-2 hover:text-ink-1"
              }`}
              title="View active alerts"
            >
              <Bell className="w-3.5 h-3.5" />
              <span className="tabular-nums">{unackAlerts.length}</span>
            </button>

            <button
              onClick={onRefresh}
              disabled={refreshing}
              className="p-1.5 rounded bg-well hover:bg-hover border border-line text-ink-2 hover:text-signal transition-colors disabled:opacity-50"
              title="Refresh telemetry and state"
            >
              <RefreshCw
                className={`w-3.5 h-3.5 ${refreshing ? "animate-spin text-signal" : ""}`}
              />
            </button>

            {currentUser && (
              <div className="flex items-center gap-1.5 pl-2 border-l border-line">
                <Badge
                  tone={
                    currentUser.role === "admin"
                      ? "cyan"
                      : currentUser.role === "read_write"
                      ? "amber"
                      : "neutral"
                  }
                >
                  {currentUser.username} · {currentUser.role.replace("_", "/")}
                </Badge>
                <button
                  onClick={onLogout}
                  className="p-1.5 rounded bg-well hover:bg-crit-bg border border-line hover:border-crit-border text-ink-2 hover:text-crit-fg transition-colors"
                  title="Sign out"
                >
                  <LogOut className="w-3.5 h-3.5" />
                </button>
              </div>
            )}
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
