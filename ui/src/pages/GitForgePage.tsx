import { useCallback, useEffect, useState } from "react";
import {
  BookOpen,
  ChevronRight,
  Code2,
  Database,
  Download,
  FileCode2,
  FilePlus2,
  Folder,
  GitBranch,
  GitCommitHorizontal,
  Plus,
  RefreshCw,
  Save,
  Search,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import type {
  ForgeBlobResponse,
  ForgeRepoOverview,
  ForgeRepoSummary,
  ForgeStatus,
  NavTab,
} from "../types/api";
import { api } from "../lib/api";
import { formatBytes, formatRelativeTime } from "../lib/format";
import {
  Badge,
  Button,
  CodeBlock,
  CopyButton,
  EmptyState,
  Panel,
  PanelHeader,
} from "../components/ui";

export function GitForgePage({
  onSelectTab,
  onNotify,
}: {
  onSelectTab: (tab: NavTab) => void;
  onNotify: (
    tone: "info" | "success" | "warning" | "error",
    title: string,
    detail?: string
  ) => void;
}) {
  const [status, setStatus] = useState<ForgeStatus | null>(null);
  const [repos, setRepos] = useState<ForgeRepoSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [installingEnroute, setInstallingEnroute] = useState(false);

  const [search, setSearch] = useState("");
  const [selectedRepo, setSelectedRepo] = useState<string | null>(null);
  const [overview, setOverview] = useState<ForgeRepoOverview | null>(null);
  const [loadingOverview, setLoadingOverview] = useState(false);
  const [activeRef, setActiveRef] = useState<string | undefined>(undefined);
  const [activePath, setActivePath] = useState("");
  const [subTab, setSubTab] = useState<"code" | "commits" | "push">("code");

  // File viewer
  const [viewingBlob, setViewingBlob] = useState<ForgeBlobResponse | null>(null);
  const [loadingBlob, setLoadingBlob] = useState(false);

  // Create Repository modal
  const [showCreateModal, setShowCreateModal] = useState(false);
  const [newRepoKey, setNewRepoKey] = useState("");
  const [newRepoDesc, setNewRepoDesc] = useState("");
  const [newRepoBranch, setNewRepoBranch] = useState("main");
  const [newRepoInitReadme, setNewRepoInitReadme] = useState(true);
  const [creatingRepo, setCreatingRepo] = useState(false);

  // Web Commit modal (Create / Edit File directly into Enroute -> RustFS S3)
  const [showCommitModal, setShowCommitModal] = useState(false);
  const [commitPath, setCommitPath] = useState("");
  const [commitContent, setCommitContent] = useState("");
  const [commitMessage, setCommitMessage] = useState("");
  const [committing, setCommitting] = useState(false);

  const loadForge = useCallback(async () => {
    setLoading(true);
    try {
      const [st, rp] = await Promise.all([
        api.getForgeStatus(),
        api.getForgeRepos(),
      ]);
      setStatus(st);
      setRepos(rp.repos);
      if (rp.repos.length > 0) {
        setSelectedRepo((cur) =>
          cur && rp.repos.some((r) => r.key === cur) ? cur : rp.repos[0].key
        );
      } else {
        setSelectedRepo(null);
        setOverview(null);
      }
    } catch (e) {
      onNotify("error", "Failed to load Git Forge", String(e));
    } finally {
      setLoading(false);
    }
  }, [onNotify]);

  const loadOverview = useCallback(
    async (repo: string, ref?: string, path = "") => {
      setLoadingOverview(true);
      try {
        const ov = await api.getForgeRepoOverview(repo, ref, path);
        setOverview(ov);
        setActiveRef(ov.active_ref);
        setActivePath(ov.path);
      } catch (e) {
        onNotify("error", `Failed to inspect '${repo}'`, String(e));
      } finally {
        setLoadingOverview(false);
      }
    },
    [onNotify]
  );

  useEffect(() => {
    void loadForge();
  }, [loadForge]);

  useEffect(() => {
    if (selectedRepo && status?.running) {
      setViewingBlob(null);
      setSubTab("code");
      void loadOverview(selectedRepo, undefined, "");
    }
  }, [selectedRepo, status?.running, loadOverview]);

  const handleQuickInstallEnroute = async () => {
    setInstallingEnroute(true);
    try {
      const res = await api.installApp("enroute-git");
      onNotify("success", "Enroute S3 Git Server Installed", res.message);
      await loadForge();
    } catch (e) {
      onNotify("error", "Enroute installation failed", String(e));
    } finally {
      setInstallingEnroute(false);
    }
  };

  const handleCreateRepo = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newRepoKey.trim()) return;
    setCreatingRepo(true);
    try {
      const res = await api.createForgeRepo({
        key: newRepoKey.trim(),
        description: newRepoDesc.trim(),
        default_branch: newRepoBranch.trim() || "main",
        init_readme: newRepoInitReadme,
      });
      onNotify("success", `Created repository '${res.key}'`, res.clone_url);
      setShowCreateModal(false);
      setNewRepoKey("");
      setNewRepoDesc("");
      await loadForge();
      setSelectedRepo(res.key);
    } catch (e) {
      onNotify("error", "Repository creation failed", String(e));
    } finally {
      setCreatingRepo(false);
    }
  };

  const handleDeleteRepo = async (key: string) => {
    if (
      !window.confirm(
        `Permanently delete repository '${key}' from Enroute and RustFS S3?`
      )
    ) {
      return;
    }
    try {
      await api.deleteForgeRepo(key);
      onNotify("warning", `Deleted repository '${key}'`);
      await loadForge();
    } catch (e) {
      onNotify("error", `Failed to delete '${key}'`, String(e));
    }
  };

  const handleOpenBlob = async (filePath: string) => {
    if (!selectedRepo || !overview) return;
    setLoadingBlob(true);
    try {
      const blob = await api.getForgeRepoBlob(
        selectedRepo,
        overview.active_ref,
        filePath
      );
      setViewingBlob(blob);
    } catch (e) {
      onNotify("error", `Failed to load '${filePath}'`, String(e));
    } finally {
      setLoadingBlob(false);
    }
  };

  const openEditorForNewFile = () => {
    const prefix = activePath ? `${activePath}/` : "";
    setCommitPath(`${prefix}notes.md`);
    setCommitContent("");
    setCommitMessage("Add file via ClusterNAS Git Forge");
    setShowCommitModal(true);
  };

  const openEditorForExistingBlob = (blob: ForgeBlobResponse) => {
    setCommitPath(blob.path);
    setCommitContent(blob.content ?? "");
    setCommitMessage(`Update ${blob.path}`);
    setShowCommitModal(true);
  };

  const handleWebCommit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedRepo || !overview) return;
    setCommitting(true);
    try {
      await api.commitForgeFile({
        repo: selectedRepo,
        branch: overview.active_ref || overview.default_branch || "main",
        path: commitPath.trim(),
        content: commitContent,
        message: commitMessage.trim() || `Update ${commitPath.trim()}`,
      });
      onNotify(
        "success",
        `Committed ${commitPath.trim()}`,
        `Stored directly in RustFS S3 via Enroute`
      );
      setShowCommitModal(false);
      setViewingBlob(null);
      await loadForge();
      await loadOverview(selectedRepo, overview.active_ref, activePath);
    } catch (e) {
      onNotify("error", "Web commit failed", String(e));
    } finally {
      setCommitting(false);
    }
  };

  const filteredRepos = repos.filter(
    (r) =>
      r.key.toLowerCase().includes(search.toLowerCase()) ||
      r.description.toLowerCase().includes(search.toLowerCase())
  );

  // If Enroute isn't running yet, offer one-click setup right here
  if (!loading && status && !status.running) {
    return (
      <div className="space-y-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-lg font-semibold text-ink-1 tracking-tight">
              Git Forge
            </h1>
            <p className="text-xs text-ink-2">
              Local GitHub/GitLab-style repository hosting backed by Enroute +
              RustFS S3
            </p>
          </div>
          <Badge tone="amber" dot>
            ENROUTE OFFLINE
          </Badge>
        </div>

        <Panel className="border-signal-border">
          <div className="p-8 text-center max-w-xl mx-auto space-y-4">
            <div className="w-12 h-12 rounded-md bg-signal-bg border border-signal-border flex items-center justify-center mx-auto text-signal">
              <GitBranch className="w-6 h-6" />
            </div>
            <div className="space-y-1.5">
              <h2 className="text-base font-semibold text-ink-1">
                Install Enroute S3 Git Server to Activate Git Forge
              </h2>
              <p className="text-xs text-ink-2 leading-relaxed">
                One click automatically creates the{" "}
                <code className="font-mono text-ink-1">enroute-git</code> bucket
                in RustFS S3, wires credentials, installs{" "}
                <code className="font-mono text-ink-1">
                  rc.d/clusternas_enroute
                </code>
                , and starts Git Smart-HTTP on port{" "}
                <code className="font-mono text-ink-1">:8480</code>.
              </p>
            </div>
            <div className="flex items-center justify-center gap-2 pt-2">
              <Button
                variant="primary"
                size="md"
                disabled={installingEnroute}
                onClick={() => void handleQuickInstallEnroute()}
              >
                <Download className="w-4 h-4" />
                {installingEnroute
                  ? "Installing & Auto-Configuring..."
                  : "One-Click Install Enroute Now"}
              </Button>
              <Button
                variant="secondary"
                size="md"
                onClick={() => onSelectTab("apps")}
              >
                Open App Store
              </Button>
            </div>
          </div>
        </Panel>
      </div>
    );
  }

  const breadcrumbs = activePath ? activePath.split("/") : [];

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-ink-1 tracking-tight">
            Git Forge
          </h1>
          <p className="text-xs text-ink-2">
            S3-backed Git repositories hosted on Enroute + RustFS S3 — clone,
            push, browse trees, and commit from the browser
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Button
            variant="primary"
            size="sm"
            onClick={() => setShowCreateModal(true)}
          >
            <Plus className="w-3.5 h-3.5" />
            New Repository
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => void loadForge()}
            disabled={loading}
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? "animate-spin" : ""}`} />
          </Button>
        </div>
      </div>

      {/* Status Strip */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3 text-xs font-mono">
        <div className="p-3 rounded bg-panel border border-line">
          <div className="text-[10px] text-ink-3 uppercase">Enroute Server</div>
          <div className="mt-1 flex items-center gap-1.5 text-ok-fg font-semibold">
            <span className="w-2 h-2 rounded-full bg-ok-dot" />
            ONLINE · :{status?.git_port ?? 8480}
          </div>
        </div>
        <div className="p-3 rounded bg-panel border border-line">
          <div className="text-[10px] text-ink-3 uppercase">Repositories</div>
          <div className="mt-1 text-ink-1 font-semibold">
            {repos.length} local {repos.length === 1 ? "repo" : "repos"}
          </div>
        </div>
        <div className="p-3 rounded bg-panel border border-line">
          <div className="text-[10px] text-ink-3 uppercase">
            RustFS S3 Bucket
          </div>
          <div className="mt-1 text-signal font-semibold flex items-center gap-1.5">
            <Database className="w-3.5 h-3.5" />
            {status?.s3_bucket ?? "enroute-git"}
          </div>
        </div>
        <div className="p-3 rounded bg-panel border border-line">
          <div className="text-[10px] text-ink-3 uppercase">
            S3 Layer Objects
          </div>
          <div className="mt-1 text-ink-1 font-semibold">
            {status?.s3_object_count ?? 0} objects ·{" "}
            {formatBytes(status?.s3_total_bytes ?? 0)}
          </div>
        </div>
      </div>

      {/* Main Split Workspace */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-5 items-start">
        {/* Left Rail: Repositories */}
        <div className="lg:col-span-4 space-y-3">
          <Panel>
            <PanelHeader
              title="Repositories"
              subtitle={`${repos.length} on RustFS S3`}
              icon={<GitBranch className="w-4 h-4" />}
              action={
                <Button
                  size="xs"
                  variant="primary"
                  onClick={() => setShowCreateModal(true)}
                >
                  <Plus className="w-3 h-3" />
                  New
                </Button>
              }
            />
            <div className="p-3 space-y-3">
              <div className="relative">
                <Search className="w-3.5 h-3.5 text-ink-3 absolute left-2.5 top-1/2 -translate-y-1/2" />
                <input
                  type="text"
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  placeholder="Filter repositories..."
                  className="w-full bg-well border border-line rounded pl-8 pr-3 py-1.5 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                />
              </div>

              {filteredRepos.length === 0 ? (
                <div className="py-8 text-center space-y-2">
                  <p className="text-xs text-ink-2">
                    {repos.length === 0
                      ? "No repositories yet."
                      : "No repositories match your filter."}
                  </p>
                  {repos.length === 0 && (
                    <Button
                      size="xs"
                      variant="primary"
                      onClick={() => setShowCreateModal(true)}
                    >
                      <Plus className="w-3 h-3" />
                      Create First Repository
                    </Button>
                  )}
                </div>
              ) : (
                <div className="space-y-1.5 max-h-[540px] overflow-y-auto">
                  {filteredRepos.map((repo) => {
                    const active = selectedRepo === repo.key;
                    return (
                      <button
                        key={repo.key}
                        onClick={() => setSelectedRepo(repo.key)}
                        className={`w-full text-left p-2.5 rounded border transition-colors ${
                          active
                            ? "bg-well border-signal-border"
                            : "bg-panel border-line hover:border-line-strong"
                        }`}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="font-mono text-xs font-semibold text-ink-1 truncate">
                            {repo.key}
                          </span>
                          <Badge tone={active ? "cyan" : "neutral"}>
                            {repo.default_branch}
                          </Badge>
                        </div>
                        {repo.description && (
                          <p className="text-[11px] text-ink-2 mt-1 line-clamp-2">
                            {repo.description}
                          </p>
                        )}
                        <div className="text-[10px] font-mono text-ink-3 mt-1.5 flex items-center justify-between">
                          <span>{repo.object_format.toUpperCase()}</span>
                          <span>
                            {repo.last_push
                              ? `pushed ${formatRelativeTime(repo.last_push)}`
                              : "ready"}
                          </span>
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          </Panel>
        </div>

        {/* Right Main Area: Repository Browser */}
        <div className="lg:col-span-8 space-y-4">
          {!selectedRepo || !overview ? (
            <Panel>
              <div className="p-8">
                <EmptyState
                  icon={<GitBranch className="w-6 h-6" />}
                  title="Select or Create a Repository"
                  description="Create a local repository with one click or push directly to http://<nas>:8480/<repo>.git — Enroute auto-creates repositories on push and persists immutable layers to RustFS S3."
                  action={
                    <Button
                      variant="primary"
                      size="sm"
                      onClick={() => setShowCreateModal(true)}
                    >
                      <Plus className="w-3.5 h-3.5" />
                      New Repository
                    </Button>
                  }
                />
              </div>
            </Panel>
          ) : (
            <>
              {/* Repo Header Card */}
              <Panel>
                <div className="p-4 space-y-3.5">
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <GitBranch className="w-4 h-4 text-signal shrink-0" />
                        <h2 className="text-base font-mono font-semibold text-ink-1 truncate">
                          {overview.key}
                        </h2>
                        <Badge tone="emerald">S3 BACKED</Badge>
                      </div>
                      {overview.description && (
                        <p className="text-xs text-ink-2 mt-1">
                          {overview.description}
                        </p>
                      )}
                    </div>
                    <div className="flex items-center gap-1.5">
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={openEditorForNewFile}
                      >
                        <FilePlus2 className="w-3.5 h-3.5" />
                        New File
                      </Button>
                      <Button
                        size="xs"
                        variant="danger"
                        onClick={() => void handleDeleteRepo(overview.key)}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </Button>
                    </div>
                  </div>

                  {/* Clone URL + Branch Switcher */}
                  <div className="flex flex-wrap items-center gap-2">
                    {overview.branches.length > 0 && (
                      <select
                        value={activeRef ?? overview.active_ref}
                        onChange={(e) => {
                          setViewingBlob(null);
                          void loadOverview(overview.key, e.target.value, "");
                        }}
                        className="bg-well border border-line rounded px-2.5 py-1.5 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                      >
                        {overview.branches.map((b) => (
                          <option key={b} value={b}>
                            branch: {b}
                          </option>
                        ))}
                        {overview.tags.map((t) => (
                          <option key={`tag:${t}`} value={t}>
                            tag: {t}
                          </option>
                        ))}
                      </select>
                    )}

                    <div className="flex-1 min-w-[220px] flex items-center justify-between gap-2 bg-well border border-line rounded px-2.5 py-1.5 text-xs font-mono">
                      <span className="text-ink-2 truncate select-all">
                        git clone {overview.clone_url}
                      </span>
                      <CopyButton
                        value={`git clone ${overview.clone_url}`}
                        label="Clone"
                      />
                    </div>
                  </div>

                  {/* Sub-tab bar */}
                  <div className="flex items-center gap-1 pt-2 border-t border-line">
                    <button
                      onClick={() => {
                        setSubTab("code");
                        setViewingBlob(null);
                      }}
                      className={`px-3 py-1.5 rounded text-xs font-mono flex items-center gap-1.5 transition-colors ${
                        subTab === "code"
                          ? "bg-well text-ink-1 border border-line-strong"
                          : "text-ink-2 hover:text-ink-1"
                      }`}
                    >
                      <Code2 className="w-3.5 h-3.5" />
                      Code
                    </button>
                    <button
                      onClick={() => setSubTab("commits")}
                      className={`px-3 py-1.5 rounded text-xs font-mono flex items-center gap-1.5 transition-colors ${
                        subTab === "commits"
                          ? "bg-well text-ink-1 border border-line-strong"
                          : "text-ink-2 hover:text-ink-1"
                      }`}
                    >
                      <GitCommitHorizontal className="w-3.5 h-3.5" />
                      Commits ({overview.commits.length})
                    </button>
                    <button
                      onClick={() => setSubTab("push")}
                      className={`px-3 py-1.5 rounded text-xs font-mono flex items-center gap-1.5 transition-colors ${
                        subTab === "push"
                          ? "bg-well text-ink-1 border border-line-strong"
                          : "text-ink-2 hover:text-ink-1"
                      }`}
                    >
                      <Terminal className="w-3.5 h-3.5" />
                      Quick Push
                    </button>
                  </div>
                </div>
              </Panel>

              {/* Sub-tab 1: Code Browser + File Viewer + README */}
              {subTab === "code" && (
                <>
                  {viewingBlob ? (
                    <Panel>
                      <PanelHeader
                        title={viewingBlob.path}
                        subtitle={`${formatBytes(viewingBlob.size)} · ${viewingBlob.ref}`}
                        icon={<FileCode2 className="w-4 h-4" />}
                        action={
                          <div className="flex items-center gap-1.5">
                            {!viewingBlob.is_binary &&
                              !viewingBlob.truncated && (
                                <Button
                                  size="xs"
                                  variant="secondary"
                                  onClick={() =>
                                    openEditorForExistingBlob(viewingBlob)
                                  }
                                >
                                  <Save className="w-3 h-3" />
                                  Edit &amp; Commit
                                </Button>
                              )}
                            {viewingBlob.content && (
                              <CopyButton
                                value={viewingBlob.content}
                                label="Copy"
                              />
                            )}
                            <Button
                              size="xs"
                              variant="ghost"
                              onClick={() => setViewingBlob(null)}
                            >
                              Back to tree
                            </Button>
                          </div>
                        }
                      />
                      <div className="p-4">
                        {viewingBlob.is_binary ? (
                          <p className="text-xs font-mono text-ink-2">
                            Binary file ({formatBytes(viewingBlob.size)}) — clone
                            the repository to inspect locally.
                          </p>
                        ) : viewingBlob.truncated ? (
                          <p className="text-xs font-mono text-ink-2">
                            File exceeds 512 KiB preview limit (
                            {formatBytes(viewingBlob.size)}).
                          </p>
                        ) : (
                          <pre className="p-3 rounded bg-well border border-line text-xs font-mono text-ink-1 overflow-x-auto leading-relaxed whitespace-pre">
                            {viewingBlob.content}
                          </pre>
                        )}
                      </div>
                    </Panel>
                  ) : (
                    <>
                      <Panel>
                        <div className="px-4 py-2.5 border-b border-line flex items-center justify-between gap-2 text-xs font-mono">
                          <div className="flex items-center gap-1 flex-wrap">
                            <button
                              onClick={() =>
                                void loadOverview(
                                  overview.key,
                                  overview.active_ref,
                                  ""
                                )
                              }
                              className="text-signal hover:underline font-semibold"
                            >
                              {overview.key}
                            </button>
                            {breadcrumbs.map((seg, i) => {
                              const nextPath = breadcrumbs
                                .slice(0, i + 1)
                                .join("/");
                              return (
                                <span
                                  key={nextPath}
                                  className="inline-flex items-center gap-1"
                                >
                                  <ChevronRight className="w-3 h-3 text-ink-3" />
                                  <button
                                    onClick={() =>
                                      void loadOverview(
                                        overview.key,
                                        overview.active_ref,
                                        nextPath
                                      )
                                    }
                                    className="text-ink-1 hover:underline"
                                  >
                                    {seg}
                                  </button>
                                </span>
                              );
                            })}
                          </div>
                          {overview.commits[0] && (
                            <span className="text-[11px] text-ink-3 truncate max-w-[45%]">
                              {overview.commits[0].short_sha} ·{" "}
                              {overview.commits[0].subject}
                            </span>
                          )}
                        </div>

                        {loadingOverview || loadingBlob ? (
                          <div className="p-6 text-xs font-mono text-ink-3">
                            Syncing repository snapshot from Enroute...
                          </div>
                        ) : overview.tree.length === 0 ? (
                          <div className="p-6 space-y-3">
                            <p className="text-xs text-ink-2">
                              This repository is currently empty. Commit a file
                              from the web UI or push from your workstation:
                            </p>
                            <CodeBlock
                              label="Push first commit"
                              code={`git init -b main ${overview.key.split("/").pop()}\ncd ${overview.key.split("/").pop()}\necho "# ${overview.key}" > README.md\ngit add README.md && git commit -m "Initial commit"\ngit push ${overview.clone_url} main`}
                            />
                          </div>
                        ) : (
                          <div className="divide-y divide-line">
                            {activePath && (
                              <button
                                onClick={() => {
                                  const parent = breadcrumbs
                                    .slice(0, -1)
                                    .join("/");
                                  void loadOverview(
                                    overview.key,
                                    overview.active_ref,
                                    parent
                                  );
                                }}
                                className="w-full px-4 py-2 text-left text-xs font-mono text-ink-2 hover:bg-well flex items-center gap-2"
                              >
                                <Folder className="w-3.5 h-3.5 text-ink-3" />
                                ..
                              </button>
                            )}
                            {overview.tree.map((entry) => (
                              <button
                                key={entry.path}
                                onClick={() => {
                                  if (entry.kind === "tree") {
                                    void loadOverview(
                                      overview.key,
                                      overview.active_ref,
                                      entry.path
                                    );
                                  } else {
                                    void handleOpenBlob(entry.path);
                                  }
                                }}
                                className="w-full px-4 py-2 text-left text-xs font-mono hover:bg-well flex items-center justify-between gap-3 transition-colors"
                              >
                                <div className="flex items-center gap-2.5 min-w-0">
                                  {entry.kind === "tree" ? (
                                    <Folder className="w-3.5 h-3.5 text-signal shrink-0" />
                                  ) : (
                                    <FileCode2 className="w-3.5 h-3.5 text-ink-3 shrink-0" />
                                  )}
                                  <span className="text-ink-1 truncate">
                                    {entry.name}
                                  </span>
                                </div>
                                <div className="flex items-center gap-4 text-[11px] text-ink-3 shrink-0">
                                  <span>{entry.oid.slice(0, 7)}</span>
                                  <span className="w-16 text-right">
                                    {entry.size != null
                                      ? formatBytes(entry.size)
                                      : "dir"}
                                  </span>
                                </div>
                              </button>
                            ))}
                          </div>
                        )}
                      </Panel>

                      {/* README Card */}
                      {overview.readme && (
                        <Panel>
                          <PanelHeader
                            title="README.md"
                            subtitle="Rendered directly from Enroute snapshot"
                            icon={<BookOpen className="w-4 h-4" />}
                          />
                          <div className="p-4">
                            <pre className="text-xs font-mono text-ink-1 whitespace-pre-wrap leading-relaxed">
                              {overview.readme}
                            </pre>
                          </div>
                        </Panel>
                      )}
                    </>
                  )}
                </>
              )}

              {/* Sub-tab 2: Commits */}
              {subTab === "commits" && (
                <Panel>
                  <PanelHeader
                    title="Commit History"
                    subtitle={`${overview.commits.length} recent commits on ${overview.active_ref}`}
                    icon={<GitCommitHorizontal className="w-4 h-4" />}
                  />
                  {overview.commits.length === 0 ? (
                    <div className="p-6 text-xs text-ink-2">
                      No commits yet on this branch.
                    </div>
                  ) : (
                    <div className="divide-y divide-line">
                      {overview.commits.map((c) => (
                        <div
                          key={c.sha}
                          className="px-4 py-3 flex flex-wrap items-center justify-between gap-2"
                        >
                          <div className="min-w-0">
                            <div className="text-xs font-medium text-ink-1">
                              {c.subject}
                            </div>
                            <div className="text-[11px] font-mono text-ink-3 mt-0.5">
                              {c.author} · {formatRelativeTime(c.date)}
                            </div>
                          </div>
                          <div className="flex items-center gap-1.5">
                            <Badge tone="neutral">{c.short_sha}</Badge>
                            <CopyButton value={c.sha} label="SHA" />
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </Panel>
              )}

              {/* Sub-tab 3: Quick Push Guide */}
              {subTab === "push" && (
                <Panel>
                  <PanelHeader
                    title="Push & Clone Commands"
                    subtitle="Standard Git Smart-HTTP backed by Enroute + RustFS S3"
                    icon={<Terminal className="w-4 h-4" />}
                  />
                  <div className="p-4 space-y-4">
                    <CodeBlock
                      label="Clone this repository"
                      code={`git clone ${overview.clone_url}`}
                    />
                    <CodeBlock
                      label="Push an existing local repository to ClusterNAS"
                      code={`git remote add vault ${overview.clone_url}\ngit push -u vault ${overview.default_branch}`}
                    />
                    <CodeBlock
                      label="Create a brand-new repo just by pushing (create_on_push enabled)"
                      code={`git init -b main my-new-project && cd my-new-project\necho "# my-new-project" > README.md\ngit add . && git commit -m "Initial commit"\ngit push ${status?.git_base_url ?? "http://vault:8480"}/my-new-project.git main`}
                    />
                  </div>
                </Panel>
              )}
            </>
          )}
        </div>
      </div>

      {/* Create Repository Modal */}
      {showCreateModal && (
        <div className="fixed inset-0 z-50 bg-black/50 flex items-center justify-center p-4">
          <div className="w-full max-w-md bg-panel border border-line-strong rounded-md shadow-2xl overflow-hidden">
            <div className="px-4 py-3 border-b border-line flex items-center justify-between">
              <div className="flex items-center gap-2 text-xs font-mono font-semibold text-ink-1">
                <Plus className="w-4 h-4 text-signal" />
                Create Local S3-Backed Repository
              </div>
              <button
                onClick={() => setShowCreateModal(false)}
                className="text-ink-3 hover:text-ink-1"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <form onSubmit={handleCreateRepo} className="p-4 space-y-3.5">
              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-2 mb-1">
                  Repository Name
                </label>
                <input
                  type="text"
                  required
                  value={newRepoKey}
                  onChange={(e) => setNewRepoKey(e.target.value)}
                  placeholder="my-app or team/my-app"
                  className="w-full bg-well border border-line rounded px-3 py-2 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                />
              </div>
              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-2 mb-1">
                  Description (optional)
                </label>
                <input
                  type="text"
                  value={newRepoDesc}
                  onChange={(e) => setNewRepoDesc(e.target.value)}
                  placeholder="Short summary of this repository"
                  className="w-full bg-well border border-line rounded px-3 py-2 text-xs text-ink-1 outline-none focus:border-signal"
                />
              </div>
              <div className="grid grid-cols-2 gap-3 items-center">
                <div>
                  <label className="block text-[11px] font-mono uppercase text-ink-2 mb-1">
                    Default Branch
                  </label>
                  <input
                    type="text"
                    value={newRepoBranch}
                    onChange={(e) => setNewRepoBranch(e.target.value)}
                    className="w-full bg-well border border-line rounded px-3 py-2 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                  />
                </div>
                <label className="flex items-center gap-2 text-xs text-ink-2 pt-4 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={newRepoInitReadme}
                    onChange={(e) => setNewRepoInitReadme(e.target.checked)}
                    className="accent-signal"
                  />
                  Initialize README.md
                </label>
              </div>
              <div className="flex justify-end gap-2 pt-2 border-t border-line">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={() => setShowCreateModal(false)}
                >
                  Cancel
                </Button>
                <Button
                  type="submit"
                  size="sm"
                  variant="primary"
                  disabled={creatingRepo || !newRepoKey.trim()}
                >
                  <Plus className="w-3.5 h-3.5" />
                  {creatingRepo ? "Creating..." : "Create Repository"}
                </Button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Web File Commit Modal */}
      {showCommitModal && overview && (
        <div className="fixed inset-0 z-50 bg-black/50 flex items-center justify-center p-4">
          <div className="w-full max-w-2xl bg-panel border border-line-strong rounded-md shadow-2xl overflow-hidden">
            <div className="px-4 py-3 border-b border-line flex items-center justify-between">
              <div className="flex items-center gap-2 text-xs font-mono font-semibold text-ink-1">
                <Save className="w-4 h-4 text-signal" />
                Commit File to {overview.key} ({overview.active_ref})
              </div>
              <button
                onClick={() => setShowCommitModal(false)}
                className="text-ink-3 hover:text-ink-1"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <form onSubmit={handleWebCommit} className="p-4 space-y-3">
              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-2 mb-1">
                  File Path
                </label>
                <input
                  type="text"
                  required
                  value={commitPath}
                  onChange={(e) => setCommitPath(e.target.value)}
                  placeholder="README.md or src/main.rs"
                  className="w-full bg-well border border-line rounded px-3 py-1.5 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                />
              </div>
              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-2 mb-1">
                  Content
                </label>
                <textarea
                  rows={12}
                  value={commitContent}
                  onChange={(e) => setCommitContent(e.target.value)}
                  className="w-full bg-well border border-line rounded p-3 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                />
              </div>
              <div>
                <label className="block text-[11px] font-mono uppercase text-ink-2 mb-1">
                  Commit Message
                </label>
                <input
                  type="text"
                  required
                  value={commitMessage}
                  onChange={(e) => setCommitMessage(e.target.value)}
                  className="w-full bg-well border border-line rounded px-3 py-1.5 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                />
              </div>
              <div className="flex justify-end gap-2 pt-2 border-t border-line">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={() => setShowCommitModal(false)}
                >
                  Cancel
                </Button>
                <Button
                  type="submit"
                  size="sm"
                  variant="primary"
                  disabled={committing || !commitPath.trim()}
                >
                  <Save className="w-3.5 h-3.5" />
                  {committing ? "Committing to S3..." : "Commit Directly"}
                </Button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
}
