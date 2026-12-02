import { useMemo, useState } from "react";
import {
  Activity,
  Camera,
  Database,
  HardDrive,
  Lock,
  Plus,
  RotateCcw,
  Shield,
  Thermometer,
  Trash2,
  Unlock,
  Wrench,
} from "lucide-react";
import type {
  CreateDatasetRequest,
  CreatePoolRequest,
  DiskInfo,
  ZfsPool,
  ZfsSnapshot,
  ZfsVdev,
} from "../types/api";
import { formatBytes } from "../lib/format";
import { Badge, Button, EmptyState, Panel, PanelHeader } from "../components/ui";
import { CreatePoolModal } from "../components/CreatePoolModal";
import { CreateDatasetModal } from "../components/CreateDatasetModal";

function DiskBayCard({
  disk,
  bayLabel,
  busyDevice,
  onSmartTest,
  onWipe,
}: {
  disk: DiskInfo;
  bayLabel: string;
  busyDevice: string | null;
  onSmartTest: (device: string) => void;
  onWipe: (device: string) => void;
}) {
  const isBoot = disk.role === "boot";
  const isToken = disk.role === "hardware_token";
  const smartPassed = disk.smart ? disk.smart.passed : true;
  const temp = disk.smart?.temperature_c ?? null;
  const tempTone =
    temp === null
      ? "text-slate-400"
      : temp >= 60
      ? "text-rose-400"
      : temp >= 50
      ? "text-amber-400"
      : "text-emerald-400";

  const roleBadge = () => {
    switch (disk.role) {
      case "boot":
        return <Badge tone="amber">BOOT PROTECTED</Badge>;
      case "pool_member":
        return <Badge tone="cyan">POOL: {disk.pool || "ZFS"}</Badge>;
      case "cache_or_log":
        return <Badge tone="cyan">CACHE/SLOG</Badge>;
      case "hardware_token":
        return <Badge tone="emerald">KEY TOKEN</Badge>;
      default:
        return <Badge tone="neutral">AVAILABLE</Badge>;
    }
  };

  return (
    <div
      className={`p-3 rounded bg-[#080b10] border transition-colors flex flex-col justify-between gap-2.5 ${
        !smartPassed
          ? "border-rose-500/50"
          : isBoot
          ? "border-amber-500/35"
          : disk.role === "pool_member"
          ? "border-[#1f2e42]"
          : "border-[#1b2432]"
      }`}
    >
      {/* Header row */}
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="flex items-center gap-1.5">
            <span
              className={`w-2 h-2 rounded-full shrink-0 ${
                !smartPassed
                  ? "bg-rose-500 shadow-[0_0_6px_#f43f5e]"
                  : disk.smart
                  ? "bg-emerald-400 shadow-[0_0_6px_#10b981]"
                  : "bg-slate-500"
              }`}
              title={
                disk.smart
                  ? smartPassed
                    ? "SMART PASSED"
                    : "SMART FAILED"
                  : "No SMART telemetry"
              }
            />
            <span className="text-[10px] font-mono uppercase text-slate-500">
              {bayLabel}
            </span>
            <span className="font-mono text-xs font-semibold text-slate-100">
              /dev/{disk.device}
            </span>
          </div>
          <div className="text-[11px] text-slate-400 truncate mt-0.5">
            {disk.descr || disk.smart?.model || "Unknown Drive"}
          </div>
        </div>

        <div className="text-right shrink-0">
          <div className="font-mono text-xs font-semibold text-slate-100 tabular-nums">
            {formatBytes(disk.mediasize_bytes, 1)}
          </div>
          <div
            className={`text-[11px] font-mono tabular-nums flex items-center justify-end gap-0.5 ${tempTone}`}
          >
            <Thermometer className="w-3 h-3" />
            {temp !== null ? `${temp}°C` : "—"}
          </div>
        </div>
      </div>

      {/* Serial & Role */}
      <div className="flex items-center justify-between gap-2 text-[10px] font-mono text-slate-500">
        <span className="truncate" title={disk.serial}>
          SN: {disk.serial || "—"}
        </span>
        {roleBadge()}
      </div>

      {/* SMART details strip */}
      <div className="flex items-center justify-between text-[10px] font-mono text-slate-500 border-t border-[#1b2432] pt-2">
        <span>
          {disk.smart?.power_on_hours != null
            ? `${disk.smart.power_on_hours.toLocaleString()}h`
            : disk.media_type.toUpperCase()}
        </span>
        <span>
          {disk.smart?.reallocated_sectors
            ? `${disk.smart.reallocated_sectors} realloc`
            : disk.smart?.wear_pct != null
            ? `Wear ${disk.smart.wear_pct}%`
            : `${disk.sectorsize}B`}
        </span>
      </div>

      {/* Actions */}
      <div className="flex items-center justify-between gap-1.5 pt-1">
        <Button
          size="xs"
          variant="secondary"
          disabled={busyDevice === disk.device}
          onClick={() => onSmartTest(disk.device)}
          className="flex-1"
        >
          <Activity className="w-3 h-3 text-cyan-400" />
          SMART Short
        </Button>
        {isBoot || isToken ? (
          <span
            className="inline-flex items-center gap-1 px-2 py-1 text-[10px] font-mono text-amber-300/80 bg-amber-500/5 border border-amber-500/20 rounded"
            title="Wipe disabled on boot/token drives"
          >
            <Shield className="w-3 h-3" />
            Protected
          </span>
        ) : (
          <Button
            size="xs"
            variant="danger"
            disabled={busyDevice === disk.device || disk.role === "pool_member"}
            onClick={() => onWipe(disk.device)}
            title={
              disk.role === "pool_member"
                ? "Destroy or detach pool before wiping"
                : "Destroy partition table and ZFS labels"
            }
          >
            <Trash2 className="w-3 h-3" />
            Wipe
          </Button>
        )}
      </div>
    </div>
  );
}

function VdevTreeRow({ vdev, depth = 0 }: { vdev: ZfsVdev; depth?: number }) {
  const healthy = vdev.state === "ONLINE";
  const hasErrors =
    vdev.read_errors > 0 || vdev.write_errors > 0 || vdev.cksum_errors > 0;
  return (
    <>
      <tr className="hover:bg-[#131a26]/50">
        <td
          className="py-1.5 pr-3 font-mono text-xs text-slate-200"
          style={{ paddingLeft: `${12 + depth * 18}px` }}
        >
          <span className="text-slate-600 mr-1.5">
            {depth > 0 ? "└─" : "▪"}
          </span>
          {vdev.name}{" "}
          <span className="text-[10px] text-slate-500">({vdev.vdev_type})</span>
        </td>
        <td className="py-1.5 px-3">
          <Badge tone={healthy ? "emerald" : "rose"} dot>
            {vdev.state}
          </Badge>
        </td>
        <td
          className={`py-1.5 px-3 text-right font-mono text-xs tabular-nums ${
            hasErrors ? "text-rose-400" : "text-slate-400"
          }`}
        >
          {vdev.read_errors} / {vdev.write_errors} / {vdev.cksum_errors}
        </td>
      </tr>
      {vdev.children.map((child, idx) => (
        <VdevTreeRow key={`${child.name}-${idx}`} vdev={child} depth={depth + 1} />
      ))}
    </>
  );
}

export function StoragePage({
  disks,
  pools,
  snapshots,
  onWipeDisk,
  onSmartTestDisk,
  onCreatePool,
  onDeletePool,
  onScrubPool,
  onCreateDataset,
  onDeleteDataset,
  onLockVolume,
  onUnlockVolume,
  onCreateSnapshot,
  onRollbackSnapshot,
  onDeleteSnapshot,
}: {
  disks: DiskInfo[];
  pools: ZfsPool[];
  snapshots: ZfsSnapshot[];
  onWipeDisk: (device: string) => Promise<void>;
  onSmartTestDisk: (device: string, mode: "short" | "long") => Promise<void>;
  onCreatePool: (req: CreatePoolRequest) => Promise<void>;
  onDeletePool: (name: string) => Promise<void>;
  onScrubPool: (name: string) => Promise<void>;
  onCreateDataset: (req: CreateDatasetRequest) => Promise<void>;
  onDeleteDataset: (name: string) => Promise<void>;
  onLockVolume: (target: string) => Promise<void>;
  onUnlockVolume: (target: string) => Promise<void>;
  onCreateSnapshot: (dataset: string, snap_name: string) => Promise<void>;
  onRollbackSnapshot: (full_name: string) => Promise<void>;
  onDeleteSnapshot: (full_name: string) => Promise<void>;
}) {
  const [poolModalOpen, setPoolModalOpen] = useState(false);
  const [datasetModalPool, setDatasetModalPool] = useState<string | null>(null);
  const [busyDevice, setBusyDevice] = useState<string | null>(null);
  const [busyPool, setBusyPool] = useState<string | null>(null);
  const [busyDataset, setBusyDataset] = useState<string | null>(null);
  const [snapDataset, setSnapDataset] = useState("");
  const [snapName, setSnapName] = useState("");
  const [creatingSnap, setCreatingSnap] = useState(false);

  const nvmeDisks = useMemo(
    () => disks.filter((d) => d.media_type === "nvme"),
    [disks]
  );
  const sataDisks = useMemo(
    () => disks.filter((d) => d.media_type === "hdd" || d.media_type === "ssd"),
    [disks]
  );
  const otherDisks = useMemo(
    () =>
      disks.filter(
        (d) =>
          d.media_type !== "nvme" &&
          d.media_type !== "hdd" &&
          d.media_type !== "ssd"
      ),
    [disks]
  );

  const allDatasets = useMemo(
    () => pools.flatMap((p) => p.datasets),
    [pools]
  );

  const effectiveSnapDataset =
    snapDataset && allDatasets.some((d) => d.name === snapDataset)
      ? snapDataset
      : allDatasets[0]?.name ?? "";

  const handleSmart = async (device: string) => {
    setBusyDevice(device);
    try {
      await onSmartTestDisk(device, "short");
    } finally {
      setBusyDevice(null);
    }
  };

  const handleWipe = async (device: string) => {
    const ok = window.confirm(
      `DESTRUCTIVE ACTION: Wipe partition table and ZFS labels on /dev/${device}?`
    );
    if (!ok) return;
    setBusyDevice(device);
    try {
      await onWipeDisk(device);
    } finally {
      setBusyDevice(null);
    }
  };

  const handleScrub = async (poolName: string) => {
    setBusyPool(poolName);
    try {
      await onScrubPool(poolName);
    } finally {
      setBusyPool(null);
    }
  };

  const handleDestroyPool = async (poolName: string) => {
    const typed = window.prompt(
      `Type the pool name "${poolName}" to permanently destroy this ZFS pool:`
    );
    if (typed !== poolName) return;
    setBusyPool(poolName);
    try {
      await onDeletePool(poolName);
    } finally {
      setBusyPool(null);
    }
  };

  const handleDeleteDataset = async (dsName: string) => {
    const ok = window.confirm(`Destroy ZFS dataset "${dsName}" and its data?`);
    if (!ok) return;
    setBusyDataset(dsName);
    try {
      await onDeleteDataset(dsName);
    } finally {
      setBusyDataset(null);
    }
  };

  const handleToggleLock = async (dsName: string, locked: boolean) => {
    setBusyDataset(dsName);
    try {
      if (locked) {
        await onUnlockVolume(dsName);
      } else {
        await onLockVolume(dsName);
      }
    } finally {
      setBusyDataset(null);
    }
  };

  const handleCreateSnapshot = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!effectiveSnapDataset || !snapName.trim()) return;
    setCreatingSnap(true);
    try {
      await onCreateSnapshot(effectiveSnapDataset, snapName.trim());
      setSnapName("");
    } finally {
      setCreatingSnap(false);
    }
  };

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-slate-100 tracking-tight">
            Storage & OpenZFS
          </h1>
          <p className="text-xs text-slate-400">
            Physical drive bay topology, SMART diagnostics, ZFS pool
            provisioning, datasets, and snapshots
          </p>
        </div>
        <div className="flex items-center gap-2">
          {pools.length > 0 && (
            <Button
              variant="secondary"
              size="md"
              onClick={() => setDatasetModalPool(pools[0].name)}
            >
              <Plus className="w-3.5 h-3.5" />
              New Dataset
            </Button>
          )}
          <Button
            variant="primary"
            size="md"
            onClick={() => setPoolModalOpen(true)}
          >
            <Plus className="w-3.5 h-3.5" />
            Create ZFS Pool
          </Button>
        </div>
      </div>

      {/* Physical Drive Bay Grid */}
      <Panel>
        <PanelHeader
          title="Physical Drive Bay Matrix"
          subtitle={`${disks.length} block devices · ${nvmeDisks.length} NVMe · ${sataDisks.length} SATA/SAS`}
          icon={<HardDrive className="w-4 h-4" />}
          action={
            <Badge tone="cyan">
              {disks.filter((d) => d.role === "available").length} AVAILABLE
            </Badge>
          }
        />

        <div className="p-4 space-y-5">
          {/* NVMe Slots */}
          <div>
            <div className="text-[11px] font-mono uppercase tracking-wider text-slate-400 mb-2.5 flex items-center justify-between">
              <span>M.2 / PCIe NVMe Slots</span>
              <span className="text-slate-500">{nvmeDisks.length} populated</span>
            </div>
            {nvmeDisks.length === 0 ? (
              <div className="p-4 rounded bg-[#080b10] border border-[#1b2432] text-xs text-slate-500">
                No NVMe drives detected.
              </div>
            ) : (
              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
                {nvmeDisks.map((disk, i) => (
                  <DiskBayCard
                    key={disk.device}
                    disk={disk}
                    bayLabel={`NVME-${i}`}
                    busyDevice={busyDevice}
                    onSmartTest={handleSmart}
                    onWipe={handleWipe}
                  />
                ))}
              </div>
            )}
          </div>

          {/* 8-Bay SATA Chassis */}
          <div>
            <div className="text-[11px] font-mono uppercase tracking-wider text-slate-400 mb-2.5 flex items-center justify-between">
              <span>8-Bay SATA / SAS Chassis</span>
              <span className="text-slate-500">{sataDisks.length} / 8 bays populated</span>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
              {Array.from({ length: Math.max(8, sataDisks.length) }).map(
                (_, idx) => {
                  const disk = sataDisks[idx];
                  if (!disk) {
                    return (
                      <div
                        key={`empty-bay-${idx}`}
                        className="p-3 rounded bg-[#080b10]/50 border border-dashed border-[#1b2432] flex flex-col items-center justify-center min-h-[136px] text-slate-600 font-mono text-xs"
                      >
                        <span>BAY {idx + 1}</span>
                        <span className="text-[10px] mt-0.5">EMPTY SLOT</span>
                      </div>
                    );
                  }
                  return (
                    <DiskBayCard
                      key={disk.device}
                      disk={disk}
                      bayLabel={`BAY ${idx + 1}`}
                      busyDevice={busyDevice}
                      onSmartTest={handleSmart}
                      onWipe={handleWipe}
                    />
                  );
                }
              )}
            </div>
          </div>

          {/* USB / Other Block Devices */}
          {otherDisks.length > 0 && (
            <div>
              <div className="text-[11px] font-mono uppercase tracking-wider text-slate-400 mb-2">
                USB / Removable Media
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
                {otherDisks.map((disk, idx) => (
                  <DiskBayCard
                    key={disk.device}
                    disk={disk}
                    bayLabel={`USB-${idx}`}
                    busyDevice={busyDevice}
                    onSmartTest={handleSmart}
                    onWipe={handleWipe}
                  />
                ))}
              </div>
            </div>
          )}
        </div>
      </Panel>

      {/* ZFS Pools & Vdev Health Trees */}
      <div className="space-y-4">
        <div className="flex items-center justify-between">
          <h2 className="text-sm font-semibold text-slate-100">
            ZFS Pools & VDEV Topology
          </h2>
          <span className="text-xs font-mono text-slate-500">
            {pools.length} active pool{pools.length === 1 ? "" : "s"}
          </span>
        </div>

        {pools.length === 0 ? (
          <Panel>
            <EmptyState
              icon={<Database className="w-8 h-8" />}
              title="No ZFS pools provisioned yet"
              description="Click 'Create ZFS Pool' above to build a RAIDZ2, RAIDZ1, or Mirror pool from your available drives."
              action={
                <Button variant="primary" onClick={() => setPoolModalOpen(true)}>
                  <Plus className="w-3.5 h-3.5" />
                  Launch Pool Wizard
                </Button>
              }
            />
          </Panel>
        ) : (
          pools.map((pool) => {
            const healthy = pool.health === "ONLINE";
            return (
              <Panel key={pool.name}>
                <PanelHeader
                  title={`Pool: ${pool.name}`}
                  subtitle={`${formatBytes(pool.alloc_bytes)} used of ${formatBytes(
                    pool.size_bytes
                  )} (${pool.cap_pct}%) · Free ${formatBytes(
                    pool.free_bytes
                  )} · Frag ${pool.frag_pct}% · Dedup ${pool.dedup}`}
                  icon={<Database className="w-4 h-4" />}
                  action={
                    <div className="flex items-center gap-2">
                      <Badge tone={healthy ? "emerald" : "rose"} dot>
                        {pool.health}
                      </Badge>
                      {pool.encrypted && (
                        <Badge
                          tone={
                            pool.key_status === "available" ? "cyan" : "amber"
                          }
                        >
                          <Lock className="w-3 h-3" />
                          {pool.key_status || "AES-256-GCM"}
                        </Badge>
                      )}
                      <Button
                        size="xs"
                        variant="secondary"
                        disabled={busyPool === pool.name}
                        onClick={() => handleScrub(pool.name)}
                      >
                        <Wrench className="w-3 h-3 text-cyan-400" />
                        Scrub
                      </Button>
                      <Button
                        size="xs"
                        variant="primary"
                        onClick={() => setDatasetModalPool(pool.name)}
                      >
                        <Plus className="w-3 h-3" />
                        Dataset
                      </Button>
                      <Button
                        size="xs"
                        variant="danger"
                        disabled={busyPool === pool.name}
                        onClick={() => handleDestroyPool(pool.name)}
                      >
                        <Trash2 className="w-3 h-3" />
                        Destroy
                      </Button>
                    </div>
                  }
                />

                <div className="p-4 space-y-4">
                  {pool.scan_summary && (
                    <div className="px-3 py-2 rounded bg-[#080b10] border border-[#1b2432] text-xs font-mono text-slate-400">
                      <span className="text-slate-500 mr-2">SCAN:</span>
                      {pool.scan_summary}
                    </div>
                  )}

                  {/* VDEV Tree */}
                  <div className="overflow-x-auto rounded border border-[#1b2432] bg-[#080b10]">
                    <table className="w-full text-left border-collapse">
                      <thead>
                        <tr className="border-b border-[#1b2432] text-[10px] font-mono uppercase text-slate-500">
                          <th className="py-2 px-3">VDEV / Device</th>
                          <th className="py-2 px-3">State</th>
                          <th className="py-2 px-3 text-right">
                            Read / Write / Cksum
                          </th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-[#1b2432]/50">
                        {pool.vdevs.map((vdev, idx) => (
                          <VdevTreeRow
                            key={`${vdev.name}-${idx}`}
                            vdev={vdev}
                          />
                        ))}
                      </tbody>
                    </table>
                  </div>
                </div>
              </Panel>
            );
          })
        )}
      </div>

      {/* Datasets Table */}
      <Panel>
        <PanelHeader
          title="ZFS Datasets"
          subtitle="Filesystem encryption status, mountpoints, quotas, and compression"
          icon={<Database className="w-4 h-4" />}
          action={
            pools.length > 0 && (
              <Button
                size="xs"
                variant="primary"
                onClick={() => setDatasetModalPool(pools[0].name)}
              >
                <Plus className="w-3 h-3" />
                Create Dataset
              </Button>
            )
          }
        />
        {allDatasets.length === 0 ? (
          <EmptyState
            title="No ZFS datasets"
            description="Create a pool first, then add encrypted datasets for RustFS, WebDAV, and workloads."
          />
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left border-collapse">
              <thead>
                <tr className="border-b border-[#1b2432] text-[10px] font-mono uppercase tracking-wider text-slate-500">
                  <th className="py-2.5 px-4">Dataset</th>
                  <th className="py-2.5 px-3">Mountpoint</th>
                  <th className="py-2.5 px-3">Encryption / Key</th>
                  <th className="py-2.5 px-3">Comp / Quota</th>
                  <th className="py-2.5 px-3 text-right">Used / Avail</th>
                  <th className="py-2.5 px-4 text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#1b2432]/70 text-xs font-mono">
                {allDatasets.map((ds) => {
                  const isEncrypted =
                    ds.encryption && ds.encryption !== "off";
                  const isLocked =
                    isEncrypted && ds.key_status === "unavailable";
                  const isRootDataset = !ds.name.includes("/");
                  return (
                    <tr key={ds.name} className="hover:bg-[#131a26]/50">
                      <td className="py-2.5 px-4 font-semibold text-slate-100">
                        {ds.name}
                      </td>
                      <td className="py-2.5 px-3 text-slate-300">
                        <span>{ds.mountpoint}</span>
                        {!ds.mounted && (
                          <Badge tone="neutral" className="ml-2">
                            UNMOUNTED
                          </Badge>
                        )}
                      </td>
                      <td className="py-2.5 px-3">
                        {isEncrypted ? (
                          <Badge tone={isLocked ? "amber" : "emerald"}>
                            {isLocked ? (
                              <Lock className="w-3 h-3" />
                            ) : (
                              <Unlock className="w-3 h-3" />
                            )}
                            {ds.encryption} · {ds.key_status}
                          </Badge>
                        ) : (
                          <Badge tone="neutral">plaintext</Badge>
                        )}
                      </td>
                      <td className="py-2.5 px-3 text-slate-400">
                        {ds.compression} · {ds.quota || "none"}
                      </td>
                      <td className="py-2.5 px-3 text-right text-slate-200 tabular-nums whitespace-nowrap">
                        {formatBytes(ds.used_bytes, 1)} /{" "}
                        <span className="text-slate-400">
                          {formatBytes(ds.avail_bytes, 1)}
                        </span>
                      </td>
                      <td className="py-2.5 px-4 text-right">
                        <div className="inline-flex items-center gap-1.5">
                          {isEncrypted && (
                            <Button
                              size="xs"
                              variant={isLocked ? "emerald" : "secondary"}
                              disabled={busyDataset === ds.name}
                              onClick={() =>
                                handleToggleLock(ds.name, Boolean(isLocked))
                              }
                            >
                              {isLocked ? (
                                <>
                                  <Unlock className="w-3 h-3" /> Unlock
                                </>
                              ) : (
                                <>
                                  <Lock className="w-3 h-3" /> Lock
                                </>
                              )}
                            </Button>
                          )}
                          {!isRootDataset && (
                            <Button
                              size="xs"
                              variant="danger"
                              disabled={busyDataset === ds.name}
                              onClick={() => handleDeleteDataset(ds.name)}
                            >
                              <Trash2 className="w-3 h-3" />
                            </Button>
                          )}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      {/* Snapshot Manager */}
      <Panel>
        <PanelHeader
          title="ZFS Snapshots"
          subtitle="Instant copy-on-write point-in-time snapshots and rollback"
          icon={<Camera className="w-4 h-4" />}
        />

        {/* Quick Create Snapshot Form */}
        {allDatasets.length > 0 && (
          <form
            onSubmit={handleCreateSnapshot}
            className="p-4 border-b border-[#1b2432] bg-[#0b0f17]/60 flex flex-wrap items-center gap-2.5"
          >
            <select
              value={effectiveSnapDataset}
              onChange={(e) => setSnapDataset(e.target.value)}
              className="bg-[#080b10] border border-[#1b2432] rounded px-3 py-1.5 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
            >
              {allDatasets.map((ds) => (
                <option key={ds.name} value={ds.name}>
                  {ds.name}
                </option>
              ))}
            </select>
            <span className="font-mono text-slate-500">@</span>
            <input
              type="text"
              required
              value={snapName}
              onChange={(e) => setSnapName(e.target.value)}
              placeholder="pre-upgrade-2026"
              className="flex-1 min-w-[180px] bg-[#080b10] border border-[#1b2432] rounded px-3 py-1.5 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
            />
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={!snapName.trim() || creatingSnap}
            >
              <Camera className="w-3.5 h-3.5" />
              {creatingSnap ? "Taking..." : "Take Snapshot"}
            </Button>
          </form>
        )}

        {snapshots.length === 0 ? (
          <EmptyState
            title="No snapshots found"
            description="Create a snapshot above to capture an immutable point-in-time state of any ZFS dataset."
          />
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left border-collapse">
              <thead>
                <tr className="border-b border-[#1b2432] text-[10px] font-mono uppercase tracking-wider text-slate-500">
                  <th className="py-2.5 px-4">Snapshot</th>
                  <th className="py-2.5 px-3">Created</th>
                  <th className="py-2.5 px-3 text-right">Used</th>
                  <th className="py-2.5 px-3 text-right">Referenced</th>
                  <th className="py-2.5 px-4 text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#1b2432]/70 text-xs font-mono">
                {snapshots.map((snap) => (
                  <tr key={snap.full_name} className="hover:bg-[#131a26]/50">
                    <td className="py-2.5 px-4 font-semibold text-slate-100">
                      <span className="text-slate-400">{snap.dataset}@</span>
                      <span className="text-cyan-300">{snap.snap_name}</span>
                    </td>
                    <td className="py-2.5 px-3 text-slate-400">
                      {snap.creation}
                    </td>
                    <td className="py-2.5 px-3 text-right text-slate-300 tabular-nums">
                      {formatBytes(snap.used_bytes, 1)}
                    </td>
                    <td className="py-2.5 px-3 text-right text-slate-300 tabular-nums">
                      {formatBytes(snap.refer_bytes, 1)}
                    </td>
                    <td className="py-2.5 px-4 text-right">
                      <div className="inline-flex items-center gap-1.5">
                        <Button
                          size="xs"
                          variant="secondary"
                          onClick={() => {
                            if (
                              window.confirm(
                                `Rollback dataset ${snap.dataset} to ${snap.full_name}? Newer changes will be discarded.`
                              )
                            ) {
                              void onRollbackSnapshot(snap.full_name);
                            }
                          }}
                        >
                          <RotateCcw className="w-3 h-3 text-amber-400" />
                          Rollback
                        </Button>
                        <Button
                          size="xs"
                          variant="danger"
                          onClick={() => {
                            if (
                              window.confirm(
                                `Delete snapshot ${snap.full_name}?`
                              )
                            ) {
                              void onDeleteSnapshot(snap.full_name);
                            }
                          }}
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
      </Panel>

      {/* Modals */}
      <CreatePoolModal
        open={poolModalOpen}
        onClose={() => setPoolModalOpen(false)}
        disks={disks}
        onSubmit={onCreatePool}
      />

      <CreateDatasetModal
        open={datasetModalPool !== null}
        onClose={() => setDatasetModalPool(null)}
        pools={pools}
        defaultPool={datasetModalPool ?? undefined}
        onSubmit={onCreateDataset}
      />
    </div>
  );
}
