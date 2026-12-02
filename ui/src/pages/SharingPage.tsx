import { useEffect, useMemo, useState } from "react";
import {
  Box,
  FolderOpen,
  Globe,
  Link2,
  Play,
  Plus,
  RefreshCw,
  RotateCw,
  ShieldAlert,
  ShieldCheck,
  Square,
  Trash2,
  Upload,
  UserPlus,
  Users,
} from "lucide-react";
import type {
  AfsStatus,
  ProtocolStatus,
  S3Bucket,
  S3Config,
  S3ObjectEntry,
  WebDavState,
  ZfsPool,
} from "../types/api";
import { api } from "../lib/api";
import {
  arrayBufferToBase64,
  copyToClipboard,
  formatBytes,
  utf8ToBase64,
} from "../lib/format";
import {
  Badge,
  Button,
  CodeBlock,
  CopyButton,
  EmptyState,
  Panel,
  PanelHeader,
} from "../components/ui";

type SharingSubTab = "s3" | "webdav" | "afs";
type SnippetKind = "aws" | "rclone" | "rc";

export function SharingPage({
  protocols,
  pools,
  hostname,
  onDisableLegacy,
  onNotify,
  onRefreshGlobal,
}: {
  protocols: ProtocolStatus | null;
  pools: ZfsPool[];
  hostname: string;
  onDisableLegacy: () => Promise<void>;
  onNotify: (
    tone: "info" | "success" | "warning" | "error",
    title: string,
    detail?: string
  ) => void;
  onRefreshGlobal: () => Promise<void>;
}) {
  const [subTab, setSubTab] = useState<SharingSubTab>("s3");
  const [snippetTab, setSnippetTab] = useState<SnippetKind>("aws");

  // S3 state
  const [s3Config, setS3Config] = useState<S3Config | null>(null);
  const [buckets, setBuckets] = useState<S3Bucket[]>([]);
  const [selectedBucket, setSelectedBucket] = useState<string | null>(null);
  const [objects, setObjects] = useState<S3ObjectEntry[]>([]);
  const [loadingObjects, setLoadingObjects] = useState(false);
  const [newBucketName, setNewBucketName] = useState("");
  const [uploadKey, setUploadKey] = useState("");
  const [uploadText, setUploadText] = useState("");
  const [uploadFile, setUploadFile] = useState<File | null>(null);
  const [uploading, setUploading] = useState(false);
  const [rustfsBusy, setRustfsBusy] = useState(false);

  // WebDAV state
  const [webdav, setWebdav] = useState<WebDavState | null>(null);
  const [shareName, setShareName] = useState("");
  const [shareUrlPath, setShareUrlPath] = useState("/files");
  const [shareFsPath, setShareFsPath] = useState("");
  const [shareDataset, setShareDataset] = useState("");
  const [shareReadOnly, setShareReadOnly] = useState(false);
  const [davUser, setDavUser] = useState("");
  const [davPass, setDavPass] = useState("");
  const [davUserRo, setDavUserRo] = useState(false);

  // AFS state
  const [afs, setAfs] = useState<AfsStatus | null>(null);
  const [afsEnabled, setAfsEnabled] = useState(false);
  const [afsCell, setAfsCell] = useState("clusternas.local");
  const [afsPath, setAfsPath] = useState("/tank/afs");
  const [savingAfs, setSavingAfs] = useState(false);
  const [disablingLegacy, setDisablingLegacy] = useState(false);

  const allDatasets = useMemo(
    () =>
      pools
        .flatMap((p) => p.datasets)
        .filter((d) => d.mountpoint && d.mountpoint !== "none" && d.mountpoint !== "legacy"),
    [pools]
  );

  const loadSharingData = async () => {
    const [s3CfgRes, bucketsRes, davRes, afsRes] = await Promise.allSettled([
      api.getS3Config(),
      api.getS3Buckets(),
      api.getWebDav(),
      api.getAfs(),
    ]);
    if (s3CfgRes.status === "fulfilled") setS3Config(s3CfgRes.value);
    if (bucketsRes.status === "fulfilled") {
      setBuckets(bucketsRes.value);
      setSelectedBucket((prev) =>
        prev && bucketsRes.value.some((b) => b.name === prev)
          ? prev
          : bucketsRes.value[0]?.name ?? null
      );
    }
    if (davRes.status === "fulfilled") setWebdav(davRes.value);
    if (afsRes.status === "fulfilled") {
      setAfs(afsRes.value);
      setAfsEnabled(afsRes.value.enabled);
      setAfsCell(afsRes.value.cell_name);
      setAfsPath(afsRes.value.data_path);
    }
  };

  useEffect(() => {
    void loadSharingData();
  }, []);

  const loadObjects = async (bucket: string) => {
    setLoadingObjects(true);
    try {
      const list = await api.getS3Objects(bucket);
      setObjects(list);
    } catch (e) {
      onNotify("error", `Failed to list objects in ${bucket}`, String(e));
    } finally {
      setLoadingObjects(false);
    }
  };

  useEffect(() => {
    if (selectedBucket) {
      void loadObjects(selectedBucket);
    } else {
      setObjects([]);
    }
  }, [selectedBucket]);

  const handleRustFsAction = async (action: "start" | "stop" | "restart") => {
    setRustfsBusy(true);
    try {
      const res = await api.controlRustFs(action);
      onNotify("success", `RustFS ${action}`, res.message);
      await Promise.all([onRefreshGlobal(), loadSharingData()]);
    } catch (e) {
      onNotify("error", `RustFS ${action} failed`, String(e));
    } finally {
      setRustfsBusy(false);
    }
  };

  const handleCreateBucket = async (e: React.FormEvent) => {
    e.preventDefault();
    const clean = newBucketName.trim().toLowerCase();
    if (!clean) return;
    try {
      await api.createS3Bucket(clean);
      setNewBucketName("");
      onNotify("success", `Bucket "${clean}" created`);
      await loadSharingData();
      setSelectedBucket(clean);
    } catch (err) {
      onNotify("error", "Create bucket failed", String(err));
    }
  };

  const handleDeleteBucket = async (name: string) => {
    if (!window.confirm(`Delete S3 bucket "${name}"?`)) return;
    try {
      await api.deleteS3Bucket(name);
      onNotify("success", `Bucket "${name}" deleted`);
      await loadSharingData();
    } catch (err) {
      onNotify("error", "Delete bucket failed", String(err));
    }
  };

  const handleUploadObject = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedBucket) return;
    const key = (uploadKey.trim() || uploadFile?.name || "").replace(/^\/+/, "");
    if (!key) {
      onNotify("warning", "Specify an object key or pick a file");
      return;
    }
    setUploading(true);
    try {
      let content_b64: string;
      let content_type = "application/octet-stream";
      if (uploadFile) {
        const buf = await uploadFile.arrayBuffer();
        content_b64 = arrayBufferToBase64(buf);
        content_type = uploadFile.type || "application/octet-stream";
      } else {
        content_b64 = utf8ToBase64(uploadText);
        content_type = "text/plain; charset=utf-8";
      }
      await api.uploadS3Object(selectedBucket, {
        key,
        content_b64,
        content_type,
      });
      setUploadKey("");
      setUploadText("");
      setUploadFile(null);
      onNotify("success", `Uploaded ${selectedBucket}/${key}`);
      await Promise.all([loadObjects(selectedBucket), loadSharingData()]);
    } catch (err) {
      onNotify("error", "Upload failed", String(err));
    } finally {
      setUploading(false);
    }
  };

  const handlePresign = async (key: string) => {
    if (!selectedBucket) return;
    try {
      const res = await api.presignS3Object(selectedBucket, key, 3600);
      await copyToClipboard(res.url);
      onNotify("success", "Presigned URL copied (1h expiry)", res.url);
    } catch (err) {
      onNotify("error", "Presign failed", String(err));
    }
  };

  const handleDeleteObject = async (key: string) => {
    if (!selectedBucket) return;
    if (!window.confirm(`Delete object "${key}" from ${selectedBucket}?`)) return;
    try {
      await api.deleteS3Object(selectedBucket, key);
      onNotify("success", `Deleted ${key}`);
      await Promise.all([loadObjects(selectedBucket), loadSharingData()]);
    } catch (err) {
      onNotify("error", "Delete object failed", String(err));
    }
  };

  const handleCreateShare = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!shareName.trim() || !shareFsPath.trim()) return;
    try {
      await api.createWebDavShare({
        name: shareName.trim(),
        url_path: shareUrlPath.startsWith("/") ? shareUrlPath : `/${shareUrlPath}`,
        fs_path: shareFsPath.trim(),
        dataset: shareDataset || undefined,
        read_only: shareReadOnly,
      });
      setShareName("");
      onNotify("success", `WebDAV share "${shareName}" created`);
      await loadSharingData();
    } catch (err) {
      onNotify("error", "Create WebDAV share failed", String(err));
    }
  };

  const handleDeleteShare = async (id: string, name: string) => {
    if (!window.confirm(`Remove WebDAV share "${name}"?`)) return;
    try {
      await api.deleteWebDavShare(id);
      onNotify("success", `Removed share "${name}"`);
      await loadSharingData();
    } catch (err) {
      onNotify("error", "Delete share failed", String(err));
    }
  };

  const handleCreateWebDavUser = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!davUser.trim() || !davPass) return;
    try {
      await api.createWebDavUser({
        username: davUser.trim(),
        password: davPass,
        read_only: davUserRo,
      });
      setDavUser("");
      setDavPass("");
      onNotify("success", `WebDAV user "${davUser}" saved`);
      await loadSharingData();
    } catch (err) {
      onNotify("error", "Save WebDAV user failed", String(err));
    }
  };

  const handleSaveAfs = async (e: React.FormEvent) => {
    e.preventDefault();
    setSavingAfs(true);
    try {
      await api.updateAfs({
        enabled: afsEnabled,
        cell_name: afsCell.trim(),
        data_path: afsPath.trim(),
      });
      onNotify("success", "OpenAFS configuration updated");
      await Promise.all([loadSharingData(), onRefreshGlobal()]);
    } catch (err) {
      onNotify("error", "Update OpenAFS failed", String(err));
    } finally {
      setSavingAfs(false);
    }
  };

  const endpoint = s3Config?.endpoint || `http://${hostname}:9000`;
  const accessKey = s3Config?.access_key || "clusternas-admin";
  const bucketExample = selectedBucket || "datasets";

  const snippets: Record<SnippetKind, { label: string; code: string }> = {
    aws: {
      label: "AWS CLI v2",
      code: `export AWS_ACCESS_KEY_ID="${accessKey}"
export AWS_SECRET_ACCESS_KEY="<your-rustfs-secret-key>"
aws --endpoint-url ${endpoint} s3 ls
aws --endpoint-url ${endpoint} s3 cp ./archive.tar.zst s3://${bucketExample}/`,
    },
    rclone: {
      label: "rclone.conf",
      code: `[clusternas]
type = s3
provider = Other
access_key_id = ${accessKey}
secret_access_key = <your-rustfs-secret-key>
endpoint = ${endpoint}
force_path_style = true

# Mount or sync:
rclone lsd clusternas:
rclone sync ~/Projects clusternas:${bucketExample}/projects`,
    },
    rc: {
      label: "RustFS / mc Client",
      code: `rc alias set clusternas ${endpoint} ${accessKey} <your-rustfs-secret-key>
rc ls clusternas/${bucketExample}
rc mirror --watch ./data clusternas/${bucketExample}/data`,
    },
  };

  const davHost =
    typeof window !== "undefined" && window.location.hostname
      ? window.location.hostname
      : hostname;
  const davPort = webdav?.port ?? 8444;

  const legacyActive =
    protocols && (!protocols.smb_disabled || !protocols.nfs_disabled);

  return (
    <div className="space-y-5">
      {/* Page Header & Sub-tab Switcher */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-slate-100 tracking-tight">
            Modern Sharing Protocols
          </h1>
          <p className="text-xs text-slate-400">
            RustFS S3 object storage, native WebDAV over HTTP/S, optional
            OpenAFS, and zero-legacy SMB/NFS enforcement
          </p>
        </div>

        <div className="inline-flex rounded bg-[#0f141d] border border-[#1b2432] p-1 gap-1">
          {(
            [
              { id: "s3", label: "RustFS (S3)" },
              { id: "webdav", label: "WebDAV" },
              { id: "afs", label: "AFS & Legacy Guardrails" },
            ] as const
          ).map((t) => (
            <button
              key={t.id}
              onClick={() => setSubTab(t.id)}
              className={`px-3 py-1.5 rounded text-xs font-medium transition-colors ${
                subTab === t.id
                  ? "bg-cyan-500/15 text-cyan-200 border border-cyan-500/40"
                  : "text-slate-400 hover:text-slate-200 border border-transparent"
              }`}
            >
              {t.label}
            </button>
          ))}
        </div>
      </div>

      {/* === TAB 1: RUSTFS S3 === */}
      {subTab === "s3" && (
        <div className="space-y-5">
          {/* Service Control + Config Strip */}
          <Panel>
            <PanelHeader
              title="RustFS High-Performance S3 Gateway"
              subtitle={`Data directory: ${s3Config?.data_dir || "/tank/s3"} · Console: ${s3Config?.console_url || `http://${hostname}:9001`}`}
              icon={<Box className="w-4 h-4" />}
              action={
                <div className="flex items-center gap-2">
                  <Badge
                    tone={
                      s3Config?.running || protocols?.rustfs.running
                        ? "emerald"
                        : "rose"
                    }
                    dot
                  >
                    {s3Config?.running || protocols?.rustfs.running
                      ? "RUNNING"
                      : "STOPPED"}
                  </Badge>
                  <Button
                    size="xs"
                    variant="emerald"
                    disabled={rustfsBusy}
                    onClick={() => handleRustFsAction("start")}
                  >
                    <Play className="w-3 h-3" /> Start
                  </Button>
                  <Button
                    size="xs"
                    variant="secondary"
                    disabled={rustfsBusy}
                    onClick={() => handleRustFsAction("restart")}
                  >
                    <RotateCw className="w-3 h-3" /> Restart
                  </Button>
                  <Button
                    size="xs"
                    variant="danger"
                    disabled={rustfsBusy}
                    onClick={() => handleRustFsAction("stop")}
                  >
                    <Square className="w-3 h-3" /> Stop
                  </Button>
                </div>
              }
            />

            <div className="p-4 space-y-4">
              {/* Endpoint & Access Key Copy Cards */}
              <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                <div className="p-3 rounded bg-[#080b10] border border-[#1b2432] flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-[10px] font-mono uppercase text-slate-500">
                      S3 API Endpoint
                    </div>
                    <div className="font-mono text-xs text-cyan-300 truncate mt-0.5">
                      {endpoint}
                    </div>
                  </div>
                  <CopyButton value={endpoint} />
                </div>

                <div className="p-3 rounded bg-[#080b10] border border-[#1b2432] flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-[10px] font-mono uppercase text-slate-500">
                      Access Key ID
                    </div>
                    <div className="font-mono text-xs text-slate-100 truncate mt-0.5">
                      {accessKey}
                    </div>
                  </div>
                  <CopyButton value={accessKey} />
                </div>

                <div className="p-3 rounded bg-[#080b10] border border-[#1b2432] flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-[10px] font-mono uppercase text-slate-500">
                      RustFS Console
                    </div>
                    <div className="font-mono text-xs text-slate-200 truncate mt-0.5">
                      {s3Config?.console_url || `http://${hostname}:9001`}
                    </div>
                  </div>
                  <CopyButton
                    value={s3Config?.console_url || `http://${hostname}:9001`}
                  />
                </div>
              </div>

              {/* Quick-connect Snippets */}
              <div className="space-y-2">
                <div className="flex items-center justify-between">
                  <span className="text-[11px] font-mono uppercase tracking-wider text-slate-400">
                    Quick-Connect Snippets
                  </span>
                  <div className="flex items-center gap-1">
                    {(["aws", "rclone", "rc"] as const).map((k) => (
                      <button
                        key={k}
                        onClick={() => setSnippetTab(k)}
                        className={`px-2.5 py-1 rounded text-[11px] font-mono transition-colors ${
                          snippetTab === k
                            ? "bg-cyan-500/15 text-cyan-200 border border-cyan-500/40"
                            : "bg-[#080b10] text-slate-400 border border-[#1b2432] hover:text-slate-200"
                        }`}
                      >
                        {k}
                      </button>
                    ))}
                  </div>
                </div>
                <CodeBlock
                  label={snippets[snippetTab].label}
                  code={snippets[snippetTab].code}
                />
              </div>
            </div>
          </Panel>

          {/* Buckets + Interactive Object Browser */}
          <div className="grid grid-cols-1 lg:grid-cols-3 gap-5">
            {/* Buckets Panel */}
            <Panel>
              <PanelHeader
                title="S3 Buckets"
                subtitle={`${buckets.length} bucket${buckets.length === 1 ? "" : "s"}`}
                icon={<FolderOpen className="w-4 h-4" />}
              />
              <form
                onSubmit={handleCreateBucket}
                className="p-3 border-b border-[#1b2432] flex gap-2"
              >
                <input
                  type="text"
                  value={newBucketName}
                  onChange={(e) => setNewBucketName(e.target.value)}
                  placeholder="new-bucket-name"
                  className="flex-1 min-w-0 bg-[#080b10] border border-[#1b2432] rounded px-2.5 py-1.5 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                />
                <Button type="submit" variant="primary" size="sm">
                  <Plus className="w-3.5 h-3.5" /> Create
                </Button>
              </form>

              {buckets.length === 0 ? (
                <EmptyState
                  title="No S3 buckets"
                  description="Create your first bucket to start storing objects."
                />
              ) : (
                <div className="divide-y divide-[#1b2432] max-h-[420px] overflow-y-auto">
                  {buckets.map((b) => {
                    const active = selectedBucket === b.name;
                    return (
                      <div
                        key={b.name}
                        onClick={() => setSelectedBucket(b.name)}
                        className={`p-3 cursor-pointer flex items-center justify-between gap-2 transition-colors ${
                          active
                            ? "bg-cyan-500/10 border-l-2 border-l-cyan-400"
                            : "hover:bg-[#131a26]/60"
                        }`}
                      >
                        <div className="min-w-0">
                          <div className="font-mono text-xs font-semibold text-slate-100 truncate">
                            {b.name}
                          </div>
                          <div className="text-[11px] font-mono text-slate-400 tabular-nums mt-0.5">
                            {b.object_count} obj · {formatBytes(b.size_bytes, 1)}
                          </div>
                        </div>
                        <Button
                          size="xs"
                          variant="ghost"
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleDeleteBucket(b.name);
                          }}
                        >
                          <Trash2 className="w-3.5 h-3.5 text-rose-400" />
                        </Button>
                      </div>
                    );
                  })}
                </div>
              )}
            </Panel>

            {/* Object Browser */}
            <Panel className="lg:col-span-2">
              <PanelHeader
                title={
                  selectedBucket
                    ? `Object Browser · s3://${selectedBucket}`
                    : "Object Browser"
                }
                subtitle="Upload files or inline objects, generate presigned URLs, and manage keys"
                icon={<Box className="w-4 h-4" />}
                action={
                  selectedBucket && (
                    <Button
                      size="xs"
                      variant="secondary"
                      onClick={() => loadObjects(selectedBucket)}
                    >
                      <RefreshCw
                        className={`w-3 h-3 ${
                          loadingObjects ? "animate-spin" : ""
                        }`}
                      />
                      Refresh
                    </Button>
                  )
                }
              />

              {!selectedBucket ? (
                <EmptyState
                  title="Select a bucket"
                  description="Choose a bucket on the left to inspect or upload objects."
                />
              ) : (
                <div className="divide-y divide-[#1b2432]">
                  {/* Upload Bar */}
                  <form
                    onSubmit={handleUploadObject}
                    className="p-4 bg-[#0b0f17]/60 space-y-2.5"
                  >
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                      <input
                        type="text"
                        value={uploadKey}
                        onChange={(e) => setUploadKey(e.target.value)}
                        placeholder="object/key.txt (defaults to filename)"
                        className="bg-[#080b10] border border-[#1b2432] rounded px-3 py-1.5 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                      />
                      <label className="flex items-center justify-between gap-2 px-3 py-1.5 rounded bg-[#080b10] border border-[#1b2432] text-xs text-slate-300 cursor-pointer hover:border-cyan-500/40">
                        <span className="truncate font-mono">
                          {uploadFile
                            ? `${uploadFile.name} (${formatBytes(uploadFile.size, 1)})`
                            : "Choose local file (optional)..."}
                        </span>
                        <input
                          type="file"
                          className="hidden"
                          onChange={(e) => {
                            const f = e.target.files?.[0] ?? null;
                            setUploadFile(f);
                            if (f && !uploadKey) setUploadKey(f.name);
                          }}
                        />
                        <Upload className="w-3.5 h-3.5 text-cyan-400 shrink-0" />
                      </label>
                    </div>

                    {!uploadFile && (
                      <textarea
                        rows={2}
                        value={uploadText}
                        onChange={(e) => setUploadText(e.target.value)}
                        placeholder="Or enter inline text content to upload directly..."
                        className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-200 outline-none focus:border-cyan-500/60"
                      />
                    )}

                    <div className="flex justify-end gap-2">
                      {uploadFile && (
                        <Button
                          size="xs"
                          variant="ghost"
                          type="button"
                          onClick={() => setUploadFile(null)}
                        >
                          Clear File
                        </Button>
                      )}
                      <Button
                        type="submit"
                        variant="primary"
                        size="sm"
                        disabled={uploading}
                      >
                        <Upload className="w-3.5 h-3.5" />
                        {uploading ? "Uploading..." : "Upload Object"}
                      </Button>
                    </div>
                  </form>

                  {/* Object List */}
                  {objects.length === 0 ? (
                    <EmptyState
                      title="Bucket is empty"
                      description="Upload a file or inline text object above."
                    />
                  ) : (
                    <div className="overflow-x-auto max-h-80 overflow-y-auto">
                      <table className="w-full text-left border-collapse">
                        <thead>
                          <tr className="border-b border-[#1b2432] text-[10px] font-mono uppercase text-slate-500">
                            <th className="py-2 px-4">Key</th>
                            <th className="py-2 px-3 text-right">Size</th>
                            <th className="py-2 px-3">Modified</th>
                            <th className="py-2 px-4 text-right">Actions</th>
                          </tr>
                        </thead>
                        <tbody className="divide-y divide-[#1b2432]/70 text-xs font-mono">
                          {objects.map((obj) => (
                            <tr
                              key={obj.key}
                              className="hover:bg-[#131a26]/50"
                            >
                              <td className="py-2 px-4 text-slate-100 break-all">
                                {obj.key}
                              </td>
                              <td className="py-2 px-3 text-right text-slate-300 tabular-nums whitespace-nowrap">
                                {formatBytes(obj.size_bytes, 1)}
                              </td>
                              <td className="py-2 px-3 text-slate-400 whitespace-nowrap">
                                {obj.last_modified || "—"}
                              </td>
                              <td className="py-2 px-4 text-right whitespace-nowrap">
                                <div className="inline-flex items-center gap-1.5">
                                  <Button
                                    size="xs"
                                    variant="secondary"
                                    onClick={() => handlePresign(obj.key)}
                                  >
                                    <Link2 className="w-3 h-3 text-cyan-400" />
                                    Presign
                                  </Button>
                                  <Button
                                    size="xs"
                                    variant="danger"
                                    onClick={() => handleDeleteObject(obj.key)}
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
                </div>
              )}
            </Panel>
          </div>
        </div>
      )}

      {/* === TAB 2: WEBDAV === */}
      {subTab === "webdav" && (
        <div className="space-y-5">
          {/* WebDAV Shares Table */}
          <Panel>
            <PanelHeader
              title="WebDAV Shares"
              subtitle={`Native HTTP/WebDAV listener on port ${davPort} · Compatible with macOS Finder (Cmd+K), Linux davfs2, and iOS Files`}
              icon={<Globe className="w-4 h-4" />}
              action={
                <Badge tone={webdav?.enabled ? "emerald" : "neutral"} dot>
                  {webdav?.enabled ? `LISTENING :${davPort}` : "DISABLED"}
                </Badge>
              }
            />

            {!webdav || webdav.shares.length === 0 ? (
              <EmptyState
                title="No WebDAV shares configured"
                description="Export any ZFS dataset mountpoint below to mount seamlessly from macOS Finder."
              />
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-left border-collapse">
                  <thead>
                    <tr className="border-b border-[#1b2432] text-[10px] font-mono uppercase text-slate-500">
                      <th className="py-2.5 px-4">Share Name</th>
                      <th className="py-2.5 px-3">Finder / WebDAV URL</th>
                      <th className="py-2.5 px-3">ZFS Path</th>
                      <th className="py-2.5 px-3">Mode</th>
                      <th className="py-2.5 px-4 text-right">Actions</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-[#1b2432]/70 text-xs font-mono">
                    {webdav.shares.map((s) => {
                      const finderUrl = `http://${davHost}:${davPort}${s.url_path}`;
                      return (
                        <tr key={s.id} className="hover:bg-[#131a26]/50">
                          <td className="py-2.5 px-4 font-semibold text-slate-100">
                            {s.name}
                          </td>
                          <td className="py-2.5 px-3 text-cyan-300">
                            {finderUrl}
                          </td>
                          <td className="py-2.5 px-3 text-slate-300">
                            {s.fs_path}
                            {s.dataset && (
                              <span className="text-slate-500 ml-1.5">
                                ({s.dataset})
                              </span>
                            )}
                          </td>
                          <td className="py-2.5 px-3">
                            <Badge tone={s.read_only ? "amber" : "emerald"}>
                              {s.read_only ? "READ-ONLY" : "READ/WRITE"}
                            </Badge>
                          </td>
                          <td className="py-2.5 px-4 text-right">
                            <div className="inline-flex items-center gap-1.5">
                              <CopyButton
                                value={finderUrl}
                                label="Finder Cmd+K URL"
                              />
                              <Button
                                size="xs"
                                variant="danger"
                                onClick={() => handleDeleteShare(s.id, s.name)}
                              >
                                <Trash2 className="w-3 h-3" />
                              </Button>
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

          {/* Create Share + User Management */}
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
            {/* Create Share Form */}
            <Panel>
              <PanelHeader
                title="Create WebDAV Share"
                subtitle="Bind a ZFS dataset mountpoint to a WebDAV URL path"
                icon={<Plus className="w-4 h-4" />}
              />
              <form onSubmit={handleCreateShare} className="p-4 space-y-3">
                {allDatasets.length > 0 && (
                  <div>
                    <label className="block text-[11px] font-mono uppercase text-slate-400 mb-1">
                      Pick from ZFS Dataset
                    </label>
                    <select
                      value={shareDataset}
                      onChange={(e) => {
                        const dsName = e.target.value;
                        setShareDataset(dsName);
                        const found = allDatasets.find(
                          (d) => d.name === dsName
                        );
                        if (found) {
                          setShareFsPath(found.mountpoint);
                          const leaf = dsName.split("/").pop() || dsName;
                          if (!shareName) setShareName(leaf);
                          setShareUrlPath(`/${leaf}`);
                        }
                      }}
                      className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none"
                    >
                      <option value="">— Custom path —</option>
                      {allDatasets.map((ds) => (
                        <option key={ds.name} value={ds.name}>
                          {ds.name} ({ds.mountpoint})
                        </option>
                      ))}
                    </select>
                  </div>
                )}

                <div className="grid grid-cols-2 gap-2.5">
                  <div>
                    <label className="block text-[11px] font-mono uppercase text-slate-400 mb-1">
                      Share Name
                    </label>
                    <input
                      type="text"
                      required
                      value={shareName}
                      onChange={(e) => setShareName(e.target.value)}
                      placeholder="Media Archive"
                      className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                    />
                  </div>
                  <div>
                    <label className="block text-[11px] font-mono uppercase text-slate-400 mb-1">
                      URL Path
                    </label>
                    <input
                      type="text"
                      required
                      value={shareUrlPath}
                      onChange={(e) => setShareUrlPath(e.target.value)}
                      placeholder="/media"
                      className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                    />
                  </div>
                </div>

                <div>
                  <label className="block text-[11px] font-mono uppercase text-slate-400 mb-1">
                    Filesystem Path
                  </label>
                  <input
                    type="text"
                    required
                    value={shareFsPath}
                    onChange={(e) => setShareFsPath(e.target.value)}
                    placeholder="/tank/media"
                    className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                  />
                </div>

                <label className="flex items-center gap-2 text-xs text-slate-300 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={shareReadOnly}
                    onChange={(e) => setShareReadOnly(e.target.checked)}
                    className="accent-cyan-400"
                  />
                  Read-only share
                </label>

                <div className="pt-1 flex justify-end">
                  <Button type="submit" variant="primary" size="md">
                    <Plus className="w-3.5 h-3.5" /> Create WebDAV Share
                  </Button>
                </div>
              </form>
            </Panel>

            {/* WebDAV Users */}
            <Panel>
              <PanelHeader
                title="WebDAV Users"
                subtitle="Argon2-hashed Basic Auth accounts"
                icon={<Users className="w-4 h-4" />}
              />
              <div className="p-4 space-y-4">
                <form
                  onSubmit={handleCreateWebDavUser}
                  className="space-y-2.5 pb-4 border-b border-[#1b2432]"
                >
                  <div className="grid grid-cols-2 gap-2.5">
                    <input
                      type="text"
                      required
                      value={davUser}
                      onChange={(e) => setDavUser(e.target.value)}
                      placeholder="username"
                      className="bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                    />
                    <input
                      type="password"
                      required
                      value={davPass}
                      onChange={(e) => setDavPass(e.target.value)}
                      placeholder="password"
                      className="bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                    />
                  </div>
                  <div className="flex items-center justify-between">
                    <label className="flex items-center gap-2 text-xs text-slate-300 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={davUserRo}
                        onChange={(e) => setDavUserRo(e.target.checked)}
                        className="accent-cyan-400"
                      />
                      Read-only account
                    </label>
                    <Button type="submit" variant="primary" size="sm">
                      <UserPlus className="w-3.5 h-3.5" /> Add / Update User
                    </Button>
                  </div>
                </form>

                {!webdav || webdav.users.length === 0 ? (
                  <div className="text-xs text-slate-500 py-2">
                    No WebDAV users configured yet.
                  </div>
                ) : (
                  <div className="space-y-1.5">
                    {webdav.users.map((u) => (
                      <div
                        key={u.username}
                        className="flex items-center justify-between px-3 py-2 rounded bg-[#080b10] border border-[#1b2432] text-xs font-mono"
                      >
                        <span className="text-slate-200">{u.username}</span>
                        <Badge tone={u.read_only ? "amber" : "emerald"}>
                          {u.read_only ? "READ-ONLY" : "READ/WRITE"}
                        </Badge>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </Panel>
          </div>
        </div>
      )}

      {/* === TAB 3: AFS & LEGACY GUARDRAILS === */}
      {subTab === "afs" && (
        <div className="space-y-5">
          {/* Security Audit Banner */}
          <Panel
            className={
              legacyActive ? "border-rose-500/50" : "border-emerald-500/35"
            }
          >
            <div className="p-5 flex flex-wrap items-center justify-between gap-4">
              <div className="flex items-start gap-3">
                {legacyActive ? (
                  <ShieldAlert className="w-6 h-6 text-rose-400 shrink-0 mt-0.5" />
                ) : (
                  <ShieldCheck className="w-6 h-6 text-emerald-400 shrink-0 mt-0.5" />
                )}
                <div>
                  <h2 className="text-sm font-semibold text-slate-100">
                    {legacyActive
                      ? "Security Audit Warning: Legacy SMB/NFS Service Active"
                      : "Zero-Legacy Protocol Audit: SMB & NFS Hardened OFF"}
                  </h2>
                  <p className="text-xs text-slate-400 mt-1 max-w-2xl">
                    ClusterNAS enforces modern authenticated transport (RustFS
                    S3, WebDAV, and optional OpenAFS). Legacy Samba (SMB/CIFS)
                    and NFSv3/v4 daemons are disabled in rc.conf and stopped by
                    policy.
                  </p>
                  <div className="flex items-center gap-2 mt-3">
                    <Badge
                      tone={protocols?.smb_disabled ?? true ? "emerald" : "rose"}
                    >
                      SMB / Samba:{" "}
                      {protocols?.smb_disabled ?? true ? "DISABLED" : "ACTIVE"}
                    </Badge>
                    <Badge
                      tone={protocols?.nfs_disabled ?? true ? "emerald" : "rose"}
                    >
                      NFS / mountd:{" "}
                      {protocols?.nfs_disabled ?? true ? "DISABLED" : "ACTIVE"}
                    </Badge>
                  </div>
                </div>
              </div>

              <Button
                variant={legacyActive ? "danger" : "secondary"}
                size="md"
                disabled={disablingLegacy}
                onClick={async () => {
                  setDisablingLegacy(true);
                  try {
                    await onDisableLegacy();
                  } finally {
                    setDisablingLegacy(false);
                  }
                }}
              >
                <ShieldAlert className="w-4 h-4" />
                {disablingLegacy
                  ? "Enforcing..."
                  : legacyActive
                  ? "Disable Legacy SMB/NFS Now"
                  : "Re-verify Hardening"}
              </Button>
            </div>
          </Panel>

          {/* Optional OpenAFS Cell Module */}
          <Panel>
            <PanelHeader
              title="OpenAFS Distributed Cell (Optional)"
              subtitle={
                afs?.notes ||
                "Kerberos-authenticated global namespace file system"
              }
              icon={<Globe className="w-4 h-4" />}
              action={
                <div className="flex items-center gap-2">
                  <Badge tone={afs?.installed ? "cyan" : "neutral"}>
                    {afs?.installed ? "INSTALLED" : "NOT INSTALLED"}
                  </Badge>
                  <Badge tone={afs?.running ? "emerald" : "neutral"} dot>
                    {afs?.running ? "RUNNING" : "STOPPED"}
                  </Badge>
                </div>
              }
            />
            <form onSubmit={handleSaveAfs} className="p-4 space-y-4 max-w-2xl">
              <label className="flex items-center gap-2.5 text-xs text-slate-200 cursor-pointer">
                <input
                  type="checkbox"
                  checked={afsEnabled}
                  onChange={(e) => setAfsEnabled(e.target.checked)}
                  className="accent-cyan-400"
                />
                Enable OpenAFS cell module on this node
              </label>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <div>
                  <label className="block text-[11px] font-mono uppercase text-slate-400 mb-1">
                    Cell Name
                  </label>
                  <input
                    type="text"
                    value={afsCell}
                    onChange={(e) => setAfsCell(e.target.value)}
                    placeholder="clusternas.local"
                    className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                  />
                </div>
                <div>
                  <label className="block text-[11px] font-mono uppercase text-slate-400 mb-1">
                    Backing ZFS Data Path
                  </label>
                  <input
                    type="text"
                    value={afsPath}
                    onChange={(e) => setAfsPath(e.target.value)}
                    placeholder="/tank/afs"
                    className="w-full bg-[#080b10] border border-[#1b2432] rounded px-3 py-2 text-xs font-mono text-slate-100 outline-none focus:border-cyan-500/60"
                  />
                </div>
              </div>

              <Button
                type="submit"
                variant="primary"
                size="md"
                disabled={savingAfs}
              >
                {savingAfs ? "Saving..." : "Save OpenAFS Configuration"}
              </Button>
            </form>
          </Panel>
        </div>
      )}
    </div>
  );
}
