import { useState } from "react";
import { Lock } from "lucide-react";
import type { CreateDatasetRequest, ZfsPool } from "../types/api";
import { Button, Modal } from "./ui";

export function CreateDatasetModal({
  open,
  onClose,
  pools,
  defaultPool,
  onSubmit,
}: {
  open: boolean;
  onClose: () => void;
  pools: ZfsPool[];
  defaultPool?: string;
  onSubmit: (req: CreateDatasetRequest) => Promise<void>;
}) {
  const initialPool = defaultPool || pools[0]?.name || "tank";
  const [pool, setPool] = useState(initialPool);
  const [datasetPath, setDatasetPath] = useState("");
  const [compression, setCompression] = useState("zstd");
  const [quota, setQuota] = useState("");
  const [recordsize, setRecordsize] = useState("128K");
  const [mountpoint, setMountpoint] = useState("");
  const [encryptWithToken, setEncryptWithToken] = useState(true);
  const [submitting, setSubmitting] = useState(false);

  const selectedPool = pools.some((p) => p.name === pool)
    ? pool
    : pools[0]?.name || pool;

  const fullName = datasetPath.trim()
    ? `${selectedPool}/${datasetPath.trim().replace(/^\/+/, "")}`
    : "";

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!fullName || submitting) return;
    setSubmitting(true);
    try {
      await onSubmit({
        name: fullName,
        compression: compression || null,
        quota: quota.trim() ? quota.trim() : null,
        recordsize: recordsize || null,
        mountpoint: mountpoint.trim() ? mountpoint.trim() : null,
        encrypt_with_token: encryptWithToken,
      });
      setDatasetPath("");
      setQuota("");
      setMountpoint("");
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="Create ZFS Dataset"
      subtitle="Provision a new filesystem dataset with compression, quota, and encryption"
      maxWidth="max-w-lg"
    >
      <form onSubmit={handleSubmit} className="space-y-4">
        <div className="grid grid-cols-3 gap-2">
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Parent Pool
            </label>
            <select
              value={selectedPool}
              onChange={(e) => setPool(e.target.value)}
              className="w-full bg-[#080b10] border border-[#1b2432] rounded px-2.5 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
            >
              {pools.map((p) => (
                <option key={p.name} value={p.name}>
                  {p.name}
                </option>
              ))}
            </select>
          </div>
          <div className="col-span-2">
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Dataset Name
            </label>
            <input
              type="text"
              required
              value={datasetPath}
              onChange={(e) => setDatasetPath(e.target.value)}
              placeholder="e.g. media or ai/models"
              className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
            />
          </div>
        </div>

        {fullName && (
          <div className="px-3 py-2 rounded bg-[#080b10] border border-[#1b2432] font-mono text-xs text-cyan-300">
            Target: {fullName}
          </div>
        )}

        <div className="grid grid-cols-3 gap-2.5">
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Compression
            </label>
            <select
              value={compression}
              onChange={(e) => setCompression(e.target.value)}
              className="w-full bg-[#080b10] border border-[#1b2432] rounded px-2.5 py-2 text-xs font-mono text-slate-100 outline-none"
            >
              <option value="zstd">zstd</option>
              <option value="lz4">lz4</option>
              <option value="off">off</option>
            </select>
          </div>
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Recordsize
            </label>
            <select
              value={recordsize}
              onChange={(e) => setRecordsize(e.target.value)}
              className="w-full bg-[#080b10] border border-[#1b2432] rounded px-2.5 py-2 text-xs font-mono text-slate-100 outline-none"
            >
              <option value="128K">128K (general)</option>
              <option value="1M">1M (media / S3)</option>
              <option value="16K">16K (database)</option>
              <option value="64K">64K</option>
            </select>
          </div>
          <div>
            <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
              Quota (optional)
            </label>
            <input
              type="text"
              value={quota}
              onChange={(e) => setQuota(e.target.value)}
              placeholder="e.g. 2T, 500G"
              className="w-full bg-[#080b10] border border-[#1b2432] rounded px-2.5 py-2 text-xs font-mono text-slate-100 outline-none"
            />
          </div>
        </div>

        <div>
          <label className="block text-[11px] font-medium uppercase tracking-wider text-slate-400 mb-1.5">
            Custom Mountpoint (optional)
          </label>
          <input
            type="text"
            value={mountpoint}
            onChange={(e) => setMountpoint(e.target.value)}
            placeholder="Leave blank for default (/<pool>/<dataset>)"
            className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none"
          />
        </div>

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
              Encrypt with Hardware Token (AES-256-GCM)
            </div>
            <div className="text-[11px] text-slate-400 mt-0.5">
              Derives a dedicated dataset key sealed in ClusterNAS Key Vault
            </div>
          </div>
        </label>

        <div className="flex justify-end gap-2 pt-2 border-t border-[#1b2432]">
          <Button variant="secondary" type="button" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            type="submit"
            disabled={!fullName || submitting}
          >
            {submitting ? "Creating..." : "Create Dataset"}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
