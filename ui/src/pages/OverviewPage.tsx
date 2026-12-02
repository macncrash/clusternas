import { useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  Cpu,
  Database,
  HardDrive,
  KeyRound,
  Lock,
  MemoryStick,
  Network,
  ShieldAlert,
  ShieldCheck,
  Unlock,
} from "lucide-react";
import type {
  Alert,
  HardwareTokenStatus,
  NavTab,
  ProtocolStatus,
  SystemTelemetry,
  ZfsPool,
} from "../types/api";
import {
  formatBackendLabel,
  formatBytes,
  formatRelativeTime,
  formatSpeed,
} from "../lib/format";
import {
  Badge,
  Button,
  EmptyState,
  KpiCard,
  Panel,
  PanelHeader,
} from "../components/ui";

export function OverviewPage({
  telemetry,
  pools,
  protocols,
  keyvault,
  alerts,
  onNavigate,
  onDisableLegacy,
  onAckAlert,
}: {
  telemetry: SystemTelemetry | null;
  pools: ZfsPool[];
  protocols: ProtocolStatus | null;
  keyvault: HardwareTokenStatus | null;
  alerts: Alert[];
  onNavigate: (tab: NavTab) => void;
  onDisableLegacy: () => Promise<void>;
  onAckAlert: (id: string) => Promise<void>;
}) {
  const [disablingLegacy, setDisablingLegacy] = useState(false);

  const totalCapacity = pools.reduce((acc, p) => acc + p.size_bytes, 0);
  const totalUsed = pools.reduce((acc, p) => acc + p.alloc_bytes, 0);
  const totalFree = pools.reduce((acc, p) => acc + p.free_bytes, 0);
  const capPct =
    totalCapacity > 0 ? Math.round((totalUsed / totalCapacity) * 100) : 0;

  const memPct =
    telemetry && telemetry.mem_total_bytes > 0
      ? Math.round((telemetry.mem_used_bytes / telemetry.mem_total_bytes) * 100)
      : 0;

  const legacyActive =
    protocols && (!protocols.smb_disabled || !protocols.nfs_disabled);

  const unackAlerts = alerts.filter((a) => !a.acknowledged);

  const handleDisableLegacy = async () => {
    setDisablingLegacy(true);
    try {
      await onDisableLegacy();
    } finally {
      setDisablingLegacy(false);
    }
  };

  return (
    <div className="space-y-5">
      {/* Page Title */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-slate-100 tracking-tight">
            System Overview
          </h1>
          <p className="text-xs text-slate-400">
            Real-time FreeBSD telemetry, ZFS storage pools, hardware key vault,
            and protocol posture
          </p>
        </div>
        {telemetry && (
          <div className="text-[11px] font-mono text-slate-500 tabular-nums">
            {telemetry.cpu_model} · {telemetry.cpu_cores} cores · synced{" "}
            {formatRelativeTime(telemetry.collected_at)}
          </div>
        )}
      </div>

      {/* KPI Strip */}
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-3.5">
        <KpiCard
          label="Total ZFS Capacity"
          value={totalCapacity > 0 ? formatBytes(totalCapacity) : "No Pools"}
          subvalue={
            pools.length > 0
              ? `${pools.length} pool${pools.length === 1 ? "" : "s"} · ${pools.filter((p) => p.health === "ONLINE").length} ONLINE`
              : "Provision storage in Storage tab"
          }
          icon={<Database className="w-4 h-4" />}
          tone={pools.some((p) => p.health !== "ONLINE") ? "rose" : "cyan"}
          barPct={capPct}
        />

        <KpiCard
          label="Used / Free Space"
          value={
            totalCapacity > 0
              ? `${formatBytes(totalUsed)} / ${formatBytes(totalFree)}`
              : "—"
          }
          subvalue={
            totalCapacity > 0
              ? `${capPct}% allocated across active vdevs`
              : "0% allocated"
          }
          icon={<HardDrive className="w-4 h-4" />}
          tone={capPct >= 90 ? "rose" : capPct >= 80 ? "amber" : "emerald"}
          barPct={capPct}
        />

        <KpiCard
          label="RAM + ZFS ARC"
          value={
            telemetry
              ? `${formatBytes(telemetry.mem_used_bytes, 1)} / ${formatBytes(
                  telemetry.mem_total_bytes,
                  1
                )}`
              : "—"
          }
          subvalue={
            telemetry
              ? `ZFS ARC Cache: ${formatBytes(telemetry.mem_arc_bytes, 1)} (${memPct}% used)`
              : "Collecting memory telemetry..."
          }
          icon={<MemoryStick className="w-4 h-4" />}
          tone={memPct > 90 ? "amber" : "cyan"}
          barPct={memPct}
        />

        <KpiCard
          label="CPU + Load Average"
          value={
            telemetry ? `${telemetry.cpu_usage_pct.toFixed(1)}%` : "—"
          }
          subvalue={
            telemetry
              ? `Load: ${telemetry.load_avg.map((v) => v.toFixed(2)).join(" / ")} · ${telemetry.cpu_cores}T`
              : "Collecting CPU telemetry..."
          }
          icon={<Cpu className="w-4 h-4" />}
          tone={
            (telemetry?.cpu_usage_pct ?? 0) > 85
              ? "rose"
              : (telemetry?.cpu_usage_pct ?? 0) > 65
              ? "amber"
              : "emerald"
          }
          barPct={telemetry?.cpu_usage_pct ?? 0}
        />
      </div>

      {/* Protocol Posture Strip */}
      <Panel>
        <div className="p-4 flex flex-wrap items-center justify-between gap-4">
          <div className="flex flex-wrap items-center gap-3">
            <span className="text-[11px] font-medium uppercase tracking-wider text-slate-400">
              Protocol Posture
            </span>
            <Badge
              tone={protocols?.rustfs.running ? "emerald" : "amber"}
              dot
            >
              RustFS S3: {protocols?.rustfs.running ? "RUNNING" : "STOPPED"}
            </Badge>
            <Badge
              tone={protocols?.webdav.running ? "emerald" : "neutral"}
              dot
            >
              WebDAV: {protocols?.webdav.running ? "RUNNING" : "OFF"}
            </Badge>
            <Badge
              tone={protocols?.afs.running ? "cyan" : "neutral"}
              dot
            >
              OpenAFS: {protocols?.afs.running ? "RUNNING" : "OPTIONAL"}
            </Badge>
            <Badge
              tone={protocols?.smb_disabled ?? true ? "emerald" : "rose"}
            >
              SMB: {protocols?.smb_disabled ?? true ? "DISABLED" : "ACTIVE"}
            </Badge>
            <Badge
              tone={protocols?.nfs_disabled ?? true ? "emerald" : "rose"}
            >
              NFS: {protocols?.nfs_disabled ?? true ? "DISABLED" : "ACTIVE"}
            </Badge>
          </div>

          <div className="flex items-center gap-2">
            {legacyActive ? (
              <Button
                variant="danger"
                size="sm"
                onClick={handleDisableLegacy}
                disabled={disablingLegacy}
              >
                <ShieldAlert className="w-3.5 h-3.5" />
                {disablingLegacy
                  ? "Hardening..."
                  : "Disable Legacy SMB/NFS"}
              </Button>
            ) : (
              <span className="inline-flex items-center gap-1.5 text-xs font-mono text-emerald-400">
                <ShieldCheck className="w-4 h-4" />
                Zero-Legacy Policy Compliant
              </span>
            )}
            <Button
              variant="secondary"
              size="xs"
              onClick={() => onNavigate("sharing")}
            >
              Manage Sharing <ArrowRight className="w-3 h-3" />
            </Button>
          </div>
        </div>
      </Panel>

      {/* Main 2-Column Grid */}
      <div className="grid grid-cols-1 xl:grid-cols-3 gap-5">
        {/* Left 2 Columns: Pools + Network Interfaces */}
        <div className="xl:col-span-2 space-y-5">
          {/* Pool Health Cards */}
          <Panel>
            <PanelHeader
              title="ZFS Pool Health"
              subtitle="Live capacity, vdev integrity, and native AES-256-GCM key status"
              icon={<Database className="w-4 h-4" />}
              action={
                <Button
                  variant="secondary"
                  size="xs"
                  onClick={() => onNavigate("storage")}
                >
                  Open Storage <ArrowRight className="w-3 h-3" />
                </Button>
              }
            />
            {pools.length === 0 ? (
              <EmptyState
                icon={<Database className="w-7 h-7" />}
                title="No ZFS pools imported"
                description="Use the Storage tab to inspect physical drive bays and provision a new RAIDZ2 / Mirror pool."
                action={
                  <Button
                    variant="primary"
                    onClick={() => onNavigate("storage")}
                  >
                    Provision Pool
                  </Button>
                }
              />
            ) : (
              <div className="p-4 grid grid-cols-1 md:grid-cols-2 gap-3.5">
                {pools.map((pool) => {
                  const healthy = pool.health === "ONLINE";
                  return (
                    <div
                      key={pool.name}
                      className="p-3.5 rounded bg-[#080b10] border border-[#1b2432] space-y-3"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <span className="font-mono text-sm font-semibold text-slate-100">
                            {pool.name}
                          </span>
                          <Badge tone={healthy ? "emerald" : "rose"} dot>
                            {pool.health}
                          </Badge>
                        </div>
                        {pool.encrypted && (
                          <Badge
                            tone={
                              pool.key_status === "available"
                                ? "cyan"
                                : "amber"
                            }
                          >
                            {pool.key_status === "available" ? (
                              <Unlock className="w-3 h-3" />
                            ) : (
                              <Lock className="w-3 h-3" />
                            )}
                            {pool.key_status ?? "encrypted"}
                          </Badge>
                        )}
                      </div>

                      <div className="space-y-1">
                        <div className="flex justify-between text-xs font-mono tabular-nums">
                          <span className="text-slate-400">
                            {formatBytes(pool.alloc_bytes)} /{" "}
                            {formatBytes(pool.size_bytes)}
                          </span>
                          <span className="text-slate-200">{pool.cap_pct}%</span>
                        </div>
                        <div className="w-full h-1.5 bg-[#0f141d] rounded-full overflow-hidden border border-[#1b2432]">
                          <div
                            className={`h-full ${
                              pool.cap_pct >= 90
                                ? "bg-rose-500"
                                : pool.cap_pct >= 80
                                ? "bg-amber-500"
                                : "bg-cyan-400"
                            }`}
                            style={{ width: `${Math.min(100, pool.cap_pct)}%` }}
                          />
                        </div>
                      </div>

                      <div className="flex items-center justify-between text-[11px] font-mono text-slate-400 pt-1 border-t border-[#1b2432]">
                        <span>{pool.datasets.length} datasets</span>
                        <span>Frag {pool.frag_pct}%</span>
                        <span>Free {formatBytes(pool.free_bytes, 1)}</span>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </Panel>

          {/* Network Interfaces Table */}
          <Panel>
            <PanelHeader
              title="Network Interfaces"
              subtitle="Physical 10GbE NICs (aq0/aq1), WireGuard tunnels (wg0), and link counters"
              icon={<Network className="w-4 h-4" />}
            />
            {!telemetry || telemetry.interfaces.length === 0 ? (
              <EmptyState
                title="No network interfaces reported"
                description="Waiting for FreeBSD ifconfig telemetry."
              />
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-left border-collapse">
                  <thead>
                    <tr className="border-b border-[#1b2432] text-[10px] font-mono uppercase tracking-wider text-slate-500">
                      <th className="py-2.5 px-4">Interface</th>
                      <th className="py-2.5 px-3">Status</th>
                      <th className="py-2.5 px-3">Speed</th>
                      <th className="py-2.5 px-3">Addresses</th>
                      <th className="py-2.5 px-3 text-right">MTU</th>
                      <th className="py-2.5 px-4 text-right">RX / TX</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-[#1b2432]/70 text-xs font-mono">
                    {telemetry.interfaces.map((iface) => {
                      const up =
                        iface.status.toLowerCase().includes("active") ||
                        iface.status.toLowerCase().includes("up");
                      const is10g = (iface.speed_mbps ?? 0) >= 10000;
                      return (
                        <tr
                          key={iface.name}
                          className="hover:bg-[#131a26]/60 transition-colors"
                        >
                          <td className="py-2.5 px-4 font-semibold text-slate-100">
                            <span className="flex items-center gap-2">
                              {iface.name}
                              {is10g && <Badge tone="cyan">10GbE</Badge>}
                              {iface.name.startsWith("wg") && (
                                <Badge tone="emerald">WG</Badge>
                              )}
                            </span>
                          </td>
                          <td className="py-2.5 px-3">
                            <Badge tone={up ? "emerald" : "neutral"} dot>
                              {iface.status}
                            </Badge>
                          </td>
                          <td className="py-2.5 px-3 text-slate-300 tabular-nums">
                            {formatSpeed(iface.speed_mbps)}
                          </td>
                          <td className="py-2.5 px-3 text-slate-300">
                            {iface.addresses.length > 0 ? (
                              <div className="flex flex-wrap gap-1">
                                {iface.addresses.map((addr) => (
                                  <span
                                    key={addr}
                                    className="px-1.5 py-0.5 rounded bg-[#080b10] border border-[#1b2432] text-[11px]"
                                  >
                                    {addr}
                                  </span>
                                ))}
                              </div>
                            ) : (
                              <span className="text-slate-500">—</span>
                            )}
                          </td>
                          <td className="py-2.5 px-3 text-right text-slate-400 tabular-nums">
                            {iface.mtu}
                          </td>
                          <td className="py-2.5 px-4 text-right text-slate-300 tabular-nums whitespace-nowrap">
                            <span className="text-cyan-300">
                              ↓ {formatBytes(iface.rx_bytes, 1)}
                            </span>{" "}
                            <span className="text-slate-600">/</span>{" "}
                            <span className="text-emerald-300">
                              ↑ {formatBytes(iface.tx_bytes, 1)}
                            </span>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </Panel>
        </div>

        {/* Right Column: Hardware Token Status + Live Alerts */}
        <div className="space-y-5">
          {/* Hardware Token Status Card */}
          <Panel>
            <PanelHeader
              title="Hardware Token Vault"
              subtitle="TPM 2.0 & USB key custody"
              icon={<KeyRound className="w-4 h-4" />}
              action={
                <Button
                  variant="secondary"
                  size="xs"
                  onClick={() => onNavigate("keyvault")}
                >
                  Vault <ArrowRight className="w-3 h-3" />
                </Button>
              }
            />
            <div className="p-4 space-y-3 text-xs">
              <div className="flex items-center justify-between py-1.5 border-b border-[#1b2432]">
                <span className="text-slate-400">Vault State</span>
                <Badge
                  tone={keyvault?.vault_unlocked ? "emerald" : "amber"}
                  dot
                >
                  {keyvault?.vault_unlocked ? "UNLOCKED" : "LOCKED"}
                </Badge>
              </div>
              <div className="flex items-center justify-between py-1.5 border-b border-[#1b2432]">
                <span className="text-slate-400">Active Backend</span>
                <span className="font-mono text-slate-200">
                  {keyvault
                    ? formatBackendLabel(keyvault.active_vault_backend)
                    : "—"}
                </span>
              </div>
              <div className="flex items-center justify-between py-1.5 border-b border-[#1b2432]">
                <span className="text-slate-400">TPM 2.0 Device</span>
                <Badge
                  tone={
                    keyvault?.tpm2_sealed
                      ? "emerald"
                      : keyvault?.tpm2_present
                      ? "cyan"
                      : "neutral"
                  }
                >
                  {keyvault?.tpm2_sealed
                    ? "SEALED"
                    : keyvault?.tpm2_present
                    ? keyvault.tpm2_device || "PRESENT"
                    : "ABSENT"}
                </Badge>
              </div>
              <div className="flex items-center justify-between py-1.5 border-b border-[#1b2432]">
                <span className="text-slate-400">USB Key Tokens</span>
                <span className="font-mono text-slate-200 tabular-nums">
                  {keyvault
                    ? `${keyvault.usb_tokens.filter((t) => t.enrolled).length} enrolled / ${keyvault.usb_tokens.length} detected`
                    : "—"}
                </span>
              </div>
              <div className="flex items-center justify-between py-1.5">
                <span className="text-slate-400">Boot Disk GELI</span>
                <span className="font-mono text-cyan-300">
                  {keyvault?.boot_geli.provider || "Not detected"}
                </span>
              </div>
            </div>
          </Panel>

          {/* Live Alerts Panel */}
          <Panel>
            <PanelHeader
              title="Live Alerts"
              subtitle={`${unackAlerts.length} unacknowledged`}
              icon={<AlertTriangle className="w-4 h-4" />}
              action={
                <Button
                  variant="secondary"
                  size="xs"
                  onClick={() => onNavigate("system")}
                >
                  All Alerts
                </Button>
              }
            />
            {unackAlerts.length === 0 ? (
              <div className="p-6 text-center space-y-1.5">
                <CheckCircle2 className="w-6 h-6 text-emerald-400 mx-auto" />
                <div className="text-xs font-medium text-slate-200">
                  All systems nominal
                </div>
                <div className="text-[11px] text-slate-500">
                  No unacknowledged hardware, ZFS, or policy alerts.
                </div>
              </div>
            ) : (
              <div className="divide-y divide-[#1b2432] max-h-80 overflow-y-auto">
                {unackAlerts.slice(0, 6).map((alert) => (
                  <div key={alert.id} className="p-3.5 space-y-1.5">
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <Badge
                          tone={
                            alert.severity === "critical"
                              ? "rose"
                              : alert.severity === "warning"
                              ? "amber"
                              : "cyan"
                          }
                        >
                          {alert.severity.toUpperCase()}
                        </Badge>
                        <span className="text-xs font-medium text-slate-100 truncate">
                          {alert.title}
                        </span>
                      </div>
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() => onAckAlert(alert.id)}
                      >
                        Ack
                      </Button>
                    </div>
                    <p className="text-[11px] text-slate-400 leading-relaxed">
                      {alert.message}
                    </p>
                    <div className="flex items-center justify-between text-[10px] font-mono text-slate-500">
                      <span>{alert.source}</span>
                      <span>{formatRelativeTime(alert.updated_at)}</span>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </Panel>
        </div>
      </div>
    </div>
  );
}
