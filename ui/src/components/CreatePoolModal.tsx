import { useMemo, useState } from "react";
import { AlertTriangle, HardDrive, Lock, ShieldCheck, Terminal } from "lucide-react";
import type { CreatePoolRequest, DiskInfo, PoolTopology } from "../types/api";
import { formatBytes } from "../lib/format";
import { Badge, Button, Modal } from "./ui";

const TOPOLOGIES: {
  id: PoolTopology;
  label: string;
  minDisks: number;
  desc: string;
}[] = [
  { id: "raidz2", label: "RAIDZ2", minDisks: 4, desc: "Double parity (recommended for 6-8 bays)" },
  { id: "raidz1", label: "RAIDZ1", minDisks: 3, desc: "Single parity" },
  { id: "mirror", label: "Mirror", minDisks: 2, desc: "1:1 redundancy, high IOPS" },
  { id: "stripe", label: "Stripe", minDisks: 1, desc: "No redundancy, max capacity" },
];

export function CreatePoolModal({
  open,
  onClose,
  disks,
  onSubmit,
}: {
  open: boolean;
  onClose: () => void;
  disks: DiskInfo[];
  onSubmit: (req: CreatePoolRequest) => Promise<void>;
}) {
  const availableDisks = useMemo(
    () => disks.filter((d) => d.role === "available"),
    [disks]
  );

  const [name, setName] = useState("tank");
  const [topology, setTopology] = useState<PoolTopology>("raidz2");
  const [selectedDisks, setSelectedDisks] = useState<string[]>([]);
  const [cacheDisks, setCacheDisks] = useState<string[]>([]);
  const [logDisks, setLogDisks] = useState<string[]>([]);
  const [ashift, setAshift] = useState<number>(12);
  const [compression, setCompression] = useState<string>("zstd");
  const [encryptWithToken, setEncryptWithToken] = useState<boolean>(true);
  const [wipeDisks, setWipeDisks] = useState<boolean>(true);
  const [force, setForce] = useState<boolean>(false);
  const [submitting, setSubmitting] = useState<boolean>(false);

  const availableNvme = useMemo(
    () =>
      availableDisks.filter(
        (d) =>
          (d.media_type === "nvme" || d.media_type === "ssd") &&
          !selectedDisks.includes(d.device)
      ),
    [availableDisks, selectedDisks]
  );

  const toggleDataDisk = (dev: string) => {
    setSelectedDisks((prev) =>
      prev.includes(dev) ? prev.filter((d) => d !== dev) : [...prev, dev]
    );
    setCacheDisks((prev) => prev.filter((d) => d !== dev));
    setLogDisks((prev) => prev.filter((d) => d !== dev));
  };

  const toggleCacheDisk = (dev: string) => {
    setCacheDisks((prev) =>
      prev.includes(dev) ? prev.filter((d) => d !== dev) : [...prev, dev]
    );
    setLogDisks((prev) => prev.filter((d) => d !== dev));
  };

  const toggleLogDisk = (dev: string) => {
    setLogDisks((prev) =>
      prev.includes(dev) ? prev.filter((d) => d !== dev) : [...prev, dev]
    );
    setCacheDisks((prev) => prev.filter((d) => d !== dev));
  };

  const selectAllSata = () => {
    const satas = availableDisks
      .filter((d) => d.media_type === "hdd" || d.media_type === "ssd")
      .map((d) => d.device);
    setSelectedDisks(satas);
    setCacheDisks((prev) => prev.filter((d) => !satas.includes(d)));
    setLogDisks((prev) => prev.filter((d) => !satas.includes(d)));
  };

  const selectedTopo = TOPOLOGIES.find((t) => t.id === topology) ?? TOPOLOGIES[0];
  const validName = /^[a-zA-Z][a-zA-Z0-9_-]{0,31}$/.test(name.trim());
  const enoughDisks = selectedDisks.length >= selectedTopo.minDisks;

  const commandPreview = useMemo(() => {
    const lines: string[] = [];
    if (wipeDisks && selectedDisks.length > 0) {
      lines.push(
        `# Pre-wipe selected disks\n${selectedDisks
          .map((d) => `gpart destroy -F /dev/${d} || true`)
          .join(" && ")}`
      );
    }
    const parts: string[] = ["zpool create"];
    if (force) parts.push("-f");
    parts.push(`-o ashift=${ashift}`);
    parts.push("-O atime=off");
    parts.push(`-O compression=${compression}`);
    if (encryptWithToken) {
      parts.push("-O encryption=aes-256-gcm");
      parts.push("-O keyformat=raw");
      parts.push(
        `-O keylocation=file:///var/run/clusternas-token/${name || "tank"}.key`
      );
    }
    parts.push(name || "tank");
    if (topology !== "stripe") {
      parts.push(topology);
    }
    parts.push(
      ...(selectedDisks.length > 0
        ? selectedDisks.map((d) => `/dev/${d}`)
        : ["<select-drives>"])
    );
    if (cacheDisks.length > 0) {
      parts.push("cache", ...cacheDisks.map((d) => `/dev/${d}`));
    }
    if (logDisks.length > 0) {
      parts.push("log", ...logDisks.map((d) => `/dev/${d}`));
    }
    lines.push(parts.join(" \\\n  "));
    return lines.join("\n\n");
  }, [
    name,
    topology,
    selectedDisks,
    cacheDisks,
    logDisks,
    ashift,
    compression,
    encryptWithToken,
    wipeDisks,
    force,
  ]);

  const estimatedCapacity = useMemo(() => {
    const sizes = selectedDisks
      .map((dev) => availableDisks.find((d) => d.device === dev)?.mediasize_bytes ?? 0)
      .filter((s) => s > 0);
    if (sizes.length === 0) return 0;
    const minSize = Math.min(...sizes);
    switch (topology) {
      case "stripe":
        return sizes.reduce((a, b) => a + b, 0);
      case "mirror":
        return minSize;
      case "raidz1":
        return minSize * Math.max(0, sizes.length - 1);
      case "raidz2":
        return minSize * Math.max(0, sizes.length - 2);
      case "raidz3":
        return minSize * Math.max(0, sizes.length - 3);
    }
  }, [selectedDisks, availableDisks, topology]);

  const handleExecute = async () => {
    if (!validName || !enoughDisks || submitting) return;
    setSubmitting(true);
    try {
      await onSubmit({
        name: name.trim(),
        topology,
        disks: selectedDisks,
        cache_disks: cacheDisks,
        log_disks: logDisks,
        ashift,
        compression,
        encrypt_with_token: encryptWithToken,
        force,
        wipe_disks: wipeDisks,
      });
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="Create ZFS Pool Wizard"
      subtitle="Provision an OpenZFS pool with optional Hardware Token AES-256-GCM encryption"
      maxWidth="max-w-3xl"
    >
      <div className="space-y-5">
        {/* Pool Name & Basics */}
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Pool Name
            </label>
            <input
              type="text"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="tank"
              className="w-full bg-[#080b10] border border-[#1b2432] focus:border-cyan-500/60 rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none"
            />
            {!validName && (
              <p className="text-[11px] text-rose-400 mt-1">
                Alphanumeric, start with letter
              </p>
            )}
          </div>
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Compression
            </label>
            <select
              value={compression}
              onChange={(e) => setCompression(e.target.value)}
              className="w-full bg-[#080b10] border border-[#1b2432] focus:border-cyan-500/60 rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none"
            >
              <option value="zstd">zstd (recommended)</option>
              <option value="lz4">lz4 (low latency)</option>
              <option value="zstd-3">zstd-3</option>
              <option value="off">off</option>
            </select>
          </div>
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Sector Alignment (ashift)
            </label>
            <select
              value={ashift}
              onChange={(e) => setAshift(Number(e.target.value))}
              className="w-full bg-[#080b10] border border-[#1b2432] focus:border-cyan-500/60 rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none"
            >
              <option value={12}>12 (4K sectors — standard)</option>
              <option value={13}>13 (8K NVMe)</option>
              <option value={9}>9 (512B legacy)</option>
            </select>
          </div>
        </div>

        {/* Topology Selector */}
        <div>
          <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-2">
            VDEV Topology
          </label>
          <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
            {TOPOLOGIES.map((t) => {
              const active = topology === t.id;
              return (
                <button
                  key={t.id}
                  type="button"
                  onClick={() => setTopology(t.id)}
                  className={`text-left p-3 rounded border transition-colors ${
                    active
                      ? "bg-cyan-500/12 border-cyan-500/50 text-cyan-100"
                      : "bg-[#080b10] border-[#1b2432] text-slate-300 hover:border-[#2a374d]"
                  }`}
                >
                  <div className="flex items-center justify-between">
                    <span className="font-mono text-xs font-semibold">
                      {t.label}
                    </span>
                    <span className="text-[10px] font-mono text-slate-400">
                      ≥{t.minDisks}
                    </span>
                  </div>
                  <div className="text-[11px] text-slate-400 mt-1 leading-snug">
                    {t.desc}
                  </div>
                </button>
              );
            })}
          </div>
        </div>

        {/* Multi-select Available Drives */}
        <div>
          <div className="flex items-center justify-between mb-2">
            <label className="text-[11px] font-medium uppercase tracking-wider text-slate-400">
              Data VDEV Drives ({selectedDisks.length} selected · Est.{" "}
              <span className="font-mono text-cyan-300">
                {formatBytes(estimatedCapacity)}
              </span>
              )
            </label>
            <div className="flex items-center gap-2">
              <Button size="xs" variant="secondary" type="button" onClick={selectAllSata}>
                Select All HDD/SSD
              </Button>
              <Button
                size="xs"
                variant="ghost"
                type="button"
                onClick={() => setSelectedDisks([])}
              >
                Clear
              </Button>
            </div>
          </div>

          {availableDisks.length === 0 ? (
            <div className="p-4 rounded bg-[#080b10] border border-[#1b2432] text-xs text-slate-400">
              No available unassigned drives detected. Wipe or release unused drives first.
            </div>
          ) : (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 max-h-48 overflow-y-auto pr-1">
              {availableDisks.map((d) => {
                const checked = selectedDisks.includes(d.device);
                return (
                  <button
                    key={d.device}
                    type="button"
                    onClick={() => toggleDataDisk(d.device)}
                    className={`flex items-center justify-between gap-2 p-2.5 rounded border text-left transition-colors ${
                      checked
                        ? "bg-cyan-500/12 border-cyan-500/50"
                        : "bg-[#080b10] border-[#1b2432] hover:border-[#2a374d]"
                    }`}
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      <HardDrive
                        className={`w-4 h-4 shrink-0 ${
                          checked ? "text-cyan-400" : "text-slate-500"
                        }`}
                      />
                      <div className="min-w-0">
                        <div className="font-mono text-xs font-semibold text-slate-100 flex items-center gap-1.5">
                          /dev/{d.device}
                          <Badge tone="neutral">{d.media_type.toUpperCase()}</Badge>
                        </div>
                        <div className="text-[11px] text-slate-400 truncate">
                          {d.descr || d.serial}
                        </div>
                      </div>
                    </div>
                    <div className="font-mono text-xs text-slate-200 tabular-nums shrink-0">
                      {formatBytes(d.mediasize_bytes, 1)}
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        {/* Optional NVMe Cache / SLOG Selector */}
        {availableNvme.length > 0 && (
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-2">
              Optional NVMe/SSD L2ARC Cache & SLOG
            </label>
            <div className="space-y-1.5">
              {availableNvme.map((d) => {
                const isCache = cacheDisks.includes(d.device);
                const isLog = logDisks.includes(d.device);
                return (
                  <div
                    key={d.device}
                    className="flex items-center justify-between gap-3 px-3 py-2 rounded bg-[#080b10] border border-[#1b2432]"
                  >
                    <div className="font-mono text-xs text-slate-200">
                      /dev/{d.device}{" "}
                      <span className="text-slate-500">
                        ({formatBytes(d.mediasize_bytes, 1)} · {d.descr})
                      </span>
                    </div>
                    <div className="flex items-center gap-1.5 shrink-0">
                      <Button
                        type="button"
                        size="xs"
                        variant={isCache ? "primary" : "secondary"}
                        onClick={() => toggleCacheDisk(d.device)}
                      >
                        L2ARC Cache
                      </Button>
                      <Button
                        type="button"
                        size="xs"
                        variant={isLog ? "primary" : "secondary"}
                        onClick={() => toggleLogDisk(d.device)}
                      >
                        SLOG Intent
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}

        {/* Security & Wipe Toggles */}
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
          <label className="flex items-start gap-2.5 p-3 rounded bg-[#080b10] border border-[#1b2432] cursor-pointer">
            <input
              type="checkbox"
              checked={encryptWithToken}
              onChange={(e) => setEncryptWithToken(e.target.checked)}
              className="mt-0.5 accent-cyan-400"
            />
            <div>
              <div className="text-xs font-medium text-slate-100 flex items-center gap-1.5">
                <Lock className="w-3.5 h-3.5 text-cyan-400" />
                AES-256-GCM Token
              </div>
              <div className="text-[11px] text-slate-400 mt-0.5">
                Native ZFS encryption bound to Key Vault
              </div>
            </div>
          </label>

          <label className="flex items-start gap-2.5 p-3 rounded bg-[#080b10] border border-[#1b2432] cursor-pointer">
            <input
              type="checkbox"
              checked={wipeDisks}
              onChange={(e) => setWipeDisks(e.target.checked)}
              className="mt-0.5 accent-amber-400"
            />
            <div>
              <div className="text-xs font-medium text-slate-100 flex items-center gap-1.5">
                <AlertTriangle className="w-3.5 h-3.5 text-amber-400" />
                Wipe Disks First
              </div>
              <div className="text-[11px] text-slate-400 mt-0.5">
                Destroy existing GPT/ZFS labels prior to create
              </div>
            </div>
          </label>

          <label className="flex items-start gap-2.5 p-3 rounded bg-[#080b10] border border-[#1b2432] cursor-pointer">
            <input
              type="checkbox"
              checked={force}
              onChange={(e) => setForce(e.target.checked)}
              className="mt-0.5 accent-rose-400"
            />
            <div>
              <div className="text-xs font-medium text-slate-100 flex items-center gap-1.5">
                <ShieldCheck className="w-3.5 h-3.5 text-slate-400" />
                Force (-f)
              </div>
              <div className="text-[11px] text-slate-400 mt-0.5">
                Override ZFS mismatched size warnings
              </div>
            </div>
          </label>
        </div>

        {/* Live ZFS Command Preview */}
        <div>
          <div className="flex items-center gap-1.5 text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
            <Terminal className="w-3.5 h-3.5 text-cyan-400" />
            Live ZFS Command Preview
          </div>
          <pre className="p-3 rounded bg-[#080b10] border border-[#1b2432] font-mono text-[11px] text-cyan-200 overflow-x-auto leading-relaxed">
            {commandPreview}
          </pre>
        </div>

        {/* Footer Actions */}
        <div className="flex items-center justify-between pt-2 border-t border-[#1b2432]">
          <div className="text-xs text-slate-400">
            {!enoughDisks ? (
              <span className="text-amber-400">
                {selectedTopo.label} requires at least {selectedTopo.minDisks} drives.
              </span>
            ) : (
              <span className="text-emerald-400 font-mono">
                Ready to provision pool &apos;{name}&apos;
              </span>
            )}
          </div>
          <div className="flex items-center gap-2">
            <Button variant="secondary" type="button" onClick={onClose}>
              Cancel
            </Button>
            <Button
              variant="primary"
              type="button"
              disabled={!validName || !enoughDisks || submitting}
              onClick={handleExecute}
            >
              {submitting ? "Provisioning..." : "Execute zpool create"}
            </Button>
          </div>
        </div>
      </div>
    </Modal>
  );
}
