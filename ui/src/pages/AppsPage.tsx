import { useEffect, useState } from "react";
import {
  ArrowUpRight,
  CheckCircle2,
  Download,
  ExternalLink,
  GitBranch,
  Package,
  Play,
  RefreshCw,
  RotateCw,
  Settings2,
  Square,
  Terminal,
  Trash2,
} from "lucide-react";
import type { AppPackage, NavTab } from "../types/api";
import { api } from "../lib/api";
import {
  Badge,
  Button,
  CodeBlock,
  CopyButton,
  Panel,
  PanelHeader,
} from "../components/ui";

const CATEGORIES = [
  "All",
  "Developer & Git",
  "Object Storage",
  "Security & Crypto",
  "Observability",
];

export function AppsPage({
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
  const [apps, setApps] = useState<AppPackage[]>([]);
  const [loading, setLoading] = useState(true);
  const [category, setCategory] = useState("All");
  const [busyApp, setBusyApp] = useState<string | null>(null);
  const [installSteps, setInstallSteps] = useState<{
    appId: string;
    message: string;
    steps: string[];
  } | null>(null);

  // Enroute 99% preconfigured optional overrides
  const [showEnrouteOpts, setShowEnrouteOpts] = useState(false);
  const [enrouteBucket, setEnrouteBucket] = useState("enroute-git");
  const [enrouteGitPort, setEnrouteGitPort] = useState(8480);

  // Logs modal
  const [logsModal, setLogsModal] = useState<{
    name: string;
    logs: string;
  } | null>(null);

  const loadApps = async () => {
    setLoading(true);
    try {
      const res = await api.getApps();
      setApps(res.apps);
    } catch (e) {
      onNotify("error", "Failed to load App Store catalog", String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void loadApps();
  }, []);

  const handleInstall = async (app: AppPackage) => {
    setBusyApp(app.id);
    try {
      const opts =
        app.id === "enroute-git"
          ? {
              bucket_name: enrouteBucket.trim() || "enroute-git",
              git_port: enrouteGitPort,
              create_on_push: true,
            }
          : undefined;
      const res = await api.installApp(app.id, opts);
      setApps(res.apps);
      if (res.steps && res.steps.length > 0) {
        setInstallSteps({
          appId: app.id,
          message: res.message,
          steps: res.steps,
        });
      }
      onNotify("success", `${app.name} installed`, res.message);
    } catch (e) {
      onNotify("error", `Failed to install ${app.name}`, String(e));
    } finally {
      setBusyApp(null);
    }
  };

  const handleControl = async (
    app: AppPackage,
    action: "start" | "stop" | "restart"
  ) => {
    setBusyApp(app.id);
    try {
      const res = await api.controlApp(app.id, action);
      setApps(res.apps);
      onNotify("success", `${app.name}: ${action}`, res.message);
    } catch (e) {
      onNotify("error", `Failed to ${action} ${app.name}`, String(e));
    } finally {
      setBusyApp(null);
    }
  };

  const handleUninstall = async (app: AppPackage) => {
    if (
      !window.confirm(
        `Uninstall ${app.name}? Your RustFS S3 buckets and stored data will be preserved.`
      )
    ) {
      return;
    }
    setBusyApp(app.id);
    try {
      const res = await api.uninstallApp(app.id, false);
      setApps(res.apps);
      onNotify("warning", `Uninstalled ${app.name}`, res.message);
    } catch (e) {
      onNotify("error", `Uninstall failed for ${app.name}`, String(e));
    } finally {
      setBusyApp(null);
    }
  };

  const handleViewLogs = async (app: AppPackage) => {
    try {
      const res = await api.getAppLogs(app.id);
      setLogsModal({
        name: app.name,
        logs: res.logs || "(No log lines recorded yet)",
      });
    } catch (e) {
      onNotify("error", `Could not fetch logs for ${app.name}`, String(e));
    }
  };

  const filtered =
    category === "All"
      ? apps
      : apps.filter((a) => a.category === category);
  const featuredApp = filtered.find((a) => a.featured);
  const regularApps = filtered.filter((a) => !a.featured);

  const installedCount = apps.filter((a) => a.installed).length;
  const runningCount = apps.filter((a) => a.running).length;

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-ink-1 tracking-tight">
            App Store
          </h1>
          <p className="text-xs text-ink-2">
            One-click packaged FreeBSD &amp; RustFS S3 apps — pre-wired with
            buckets, encrypted ZFS storage, and rc.d services
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Badge tone="emerald" dot>
            {runningCount} RUNNING · {installedCount}/{apps.length} INSTALLED
          </Badge>
          <Button
            size="sm"
            variant="secondary"
            onClick={() => void loadApps()}
            disabled={loading}
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? "animate-spin" : ""}`} />
            Refresh
          </Button>
        </div>
      </div>

      {/* Category Filter Bar */}
      <div className="flex flex-wrap items-center gap-1.5">
        {CATEGORIES.map((cat) => (
          <button
            key={cat}
            onClick={() => setCategory(cat)}
            className={`px-3 py-1.5 rounded text-xs font-mono transition-colors border ${
              category === cat
                ? "bg-signal text-white border-signal"
                : "bg-panel text-ink-2 border-line hover:text-ink-1 hover:border-line-strong"
            }`}
          >
            {cat}
          </button>
        ))}
      </div>

      {/* Installation Receipt Banner */}
      {installSteps && (
        <Panel className="border-ok-border bg-ok-bg">
          <div className="p-4 space-y-2.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-xs font-semibold text-ok-fg">
                <CheckCircle2 className="w-4 h-4" />
                {installSteps.message}
              </div>
              <div className="flex items-center gap-2">
                {installSteps.appId === "enroute-git" && (
                  <Button
                    size="xs"
                    variant="primary"
                    onClick={() => onSelectTab("forge")}
                  >
                    <GitBranch className="w-3.5 h-3.5" />
                    Open Git Forge
                  </Button>
                )}
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => setInstallSteps(null)}
                >
                  Dismiss
                </Button>
              </div>
            </div>
            <ul className="space-y-1 text-xs font-mono text-ink-1">
              {installSteps.steps.map((st, idx) => (
                <li key={idx} className="flex items-start gap-2">
                  <span className="text-ok-fg">✓</span>
                  <span>{st}</span>
                </li>
              ))}
            </ul>
          </div>
        </Panel>
      )}

      {/* Featured Flagship App: Enroute S3 Git Server */}
      {featuredApp && (
        <Panel className="border-signal-border">
          <PanelHeader
            title={featuredApp.name}
            subtitle={featuredApp.tagline}
            icon={<GitBranch className="w-4 h-4" />}
            action={
              <div className="flex items-center gap-2">
                <Badge tone="neutral">{featuredApp.license}</Badge>
                <Badge
                  tone={
                    featuredApp.running
                      ? "emerald"
                      : featuredApp.installed
                      ? "amber"
                      : "cyan"
                  }
                  dot
                >
                  {featuredApp.running
                    ? "RUNNING"
                    : featuredApp.installed
                    ? "STOPPED"
                    : "ONE-CLICK READY"}
                </Badge>
              </div>
            }
          />
          <div className="p-4 space-y-4">
            <div className="grid grid-cols-1 lg:grid-cols-3 gap-4">
              <div className="lg:col-span-2 space-y-3">
                <p className="text-xs text-ink-2 leading-relaxed">
                  {featuredApp.description}
                </p>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 text-xs font-mono">
                  <div className="p-2.5 rounded bg-well border border-line">
                    <div className="text-[10px] text-ink-3 uppercase">
                      Object Storage Backend
                    </div>
                    <div className="text-ink-1 mt-1">
                      {featuredApp.storage_backend}
                    </div>
                  </div>
                  <div className="p-2.5 rounded bg-well border border-line">
                    <div className="text-[10px] text-ink-3 uppercase">
                      Git Smart-HTTP Endpoint
                    </div>
                    <div className="text-signal mt-1 truncate">
                      {featuredApp.endpoints[0] || "—"}
                    </div>
                  </div>
                </div>

                {/* Optional pre-install overrides */}
                {!featuredApp.installed && (
                  <div className="space-y-2">
                    <button
                      type="button"
                      onClick={() => setShowEnrouteOpts((v) => !v)}
                      className="inline-flex items-center gap-1.5 text-[11px] font-mono text-ink-2 hover:text-ink-1"
                    >
                      <Settings2 className="w-3.5 h-3.5" />
                      {showEnrouteOpts
                        ? "Hide custom bucket/port options"
                        : "Customize bucket or port (optional — 99% preconfigured)"}
                    </button>
                    {showEnrouteOpts && (
                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 p-3 rounded bg-well border border-line">
                        <div>
                          <label className="block text-[10px] font-mono uppercase text-ink-3 mb-1">
                            RustFS S3 Bucket
                          </label>
                          <input
                            type="text"
                            value={enrouteBucket}
                            onChange={(e) => setEnrouteBucket(e.target.value)}
                            className="w-full bg-panel border border-line rounded px-2.5 py-1.5 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                          />
                        </div>
                        <div>
                          <label className="block text-[10px] font-mono uppercase text-ink-3 mb-1">
                            Git HTTP Listen Port
                          </label>
                          <input
                            type="number"
                            value={enrouteGitPort}
                            onChange={(e) =>
                              setEnrouteGitPort(Number(e.target.value) || 8480)
                            }
                            className="w-full bg-panel border border-line rounded px-2.5 py-1.5 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                          />
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </div>

              {/* 99% Auto-Configuration Checklist */}
              <div className="p-3 rounded bg-well border border-line space-y-2">
                <div className="text-[10px] font-mono uppercase tracking-wider text-ink-3">
                  Automatic One-Click Setup
                </div>
                <ul className="space-y-1.5 text-[11px] text-ink-2">
                  {featuredApp.auto_config_summary.map((item, idx) => (
                    <li key={idx} className="flex items-start gap-2">
                      <CheckCircle2 className="w-3.5 h-3.5 text-ok-fg shrink-0 mt-0.5" />
                      <span>{item}</span>
                    </li>
                  ))}
                </ul>
              </div>
            </div>

            {/* Action Bar */}
            <div className="flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-line">
              <div className="flex items-center gap-3 text-[11px] font-mono text-ink-3">
                <span>v{featuredApp.version}</span>
                <span>·</span>
                <a
                  href={featuredApp.homepage}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex items-center gap-1 text-ink-2 hover:text-ink-1"
                >
                  enroute-sh/enroute
                  <ExternalLink className="w-3 h-3" />
                </a>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                {featuredApp.installed && featuredApp.open_tab && (
                  <Button
                    variant="primary"
                    size="md"
                    onClick={() => onSelectTab(featuredApp.open_tab!)}
                  >
                    <GitBranch className="w-4 h-4" />
                    Open Git Forge
                    <ArrowUpRight className="w-3.5 h-3.5" />
                  </Button>
                )}

                {!featuredApp.installed ? (
                  <Button
                    variant="primary"
                    size="md"
                    disabled={busyApp === featuredApp.id}
                    onClick={() => void handleInstall(featuredApp)}
                  >
                    <Download className="w-4 h-4" />
                    {busyApp === featuredApp.id
                      ? "Installing & Configuring..."
                      : "One-Click Install & Auto-Configure"}
                  </Button>
                ) : (
                  <>
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={busyApp === featuredApp.id}
                      onClick={() =>
                        void handleControl(
                          featuredApp,
                          featuredApp.running ? "restart" : "start"
                        )
                      }
                    >
                      {featuredApp.running ? (
                        <RotateCw className="w-3.5 h-3.5" />
                      ) : (
                        <Play className="w-3.5 h-3.5" />
                      )}
                      {featuredApp.running ? "Restart" : "Start"}
                    </Button>
                    {featuredApp.running && (
                      <Button
                        size="sm"
                        variant="secondary"
                        disabled={busyApp === featuredApp.id}
                        onClick={() => void handleControl(featuredApp, "stop")}
                      >
                        <Square className="w-3.5 h-3.5" />
                        Stop
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => void handleViewLogs(featuredApp)}
                    >
                      <Terminal className="w-3.5 h-3.5" />
                      Logs
                    </Button>
                    <Button
                      size="sm"
                      variant="danger"
                      disabled={busyApp === featuredApp.id}
                      onClick={() => void handleUninstall(featuredApp)}
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                      Uninstall
                    </Button>
                  </>
                )}
              </div>
            </div>
          </div>
        </Panel>
      )}

      {/* Catalog Grid */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        {regularApps.map((app) => (
          <Panel key={app.id}>
            <PanelHeader
              title={app.name}
              subtitle={app.tagline}
              icon={<Package className="w-4 h-4" />}
              action={
                <Badge
                  tone={
                    app.running
                      ? "emerald"
                      : app.installed
                      ? "amber"
                      : "neutral"
                  }
                  dot
                >
                  {app.running
                    ? "RUNNING"
                    : app.installed
                    ? "INSTALLED"
                    : "AVAILABLE"}
                </Badge>
              }
            />
            <div className="p-4 space-y-3.5">
              <p className="text-xs text-ink-2 leading-relaxed">
                {app.description}
              </p>

              <div className="grid grid-cols-2 gap-2 text-[11px] font-mono">
                <div className="p-2 rounded bg-well border border-line">
                  <div className="text-[10px] text-ink-3 uppercase">
                    Category
                  </div>
                  <div className="text-ink-1 mt-0.5">{app.category}</div>
                </div>
                <div className="p-2 rounded bg-well border border-line">
                  <div className="text-[10px] text-ink-3 uppercase">
                    Storage
                  </div>
                  <div className="text-ink-1 mt-0.5 truncate">
                    {app.storage_backend}
                  </div>
                </div>
              </div>

              {app.endpoints.length > 0 && (
                <div className="p-2 rounded bg-well border border-line flex items-center justify-between gap-2 text-[11px] font-mono">
                  <span className="text-ink-2 truncate">{app.endpoints[0]}</span>
                  <CopyButton value={app.endpoints[0]} label="Copy" />
                </div>
              )}

              <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-line">
                <span className="text-[11px] font-mono text-ink-3">
                  {app.version} · {app.license}
                </span>
                <div className="flex flex-wrap items-center gap-1.5">
                  {app.open_tab && app.installed && (
                    <Button
                      size="xs"
                      variant="secondary"
                      onClick={() => onSelectTab(app.open_tab!)}
                    >
                      Open
                      <ArrowUpRight className="w-3 h-3" />
                    </Button>
                  )}
                  {!app.installed && app.can_install && (
                    <Button
                      size="xs"
                      variant="primary"
                      disabled={busyApp === app.id}
                      onClick={() => void handleInstall(app)}
                    >
                      <Download className="w-3 h-3" />
                      {busyApp === app.id ? "Installing..." : "One-Click Install"}
                    </Button>
                  )}
                  {app.installed && app.can_control && (
                    <Button
                      size="xs"
                      variant="secondary"
                      disabled={busyApp === app.id}
                      onClick={() =>
                        void handleControl(
                          app,
                          app.running ? "restart" : "start"
                        )
                      }
                    >
                      {app.running ? (
                        <RotateCw className="w-3 h-3" />
                      ) : (
                        <Play className="w-3 h-3" />
                      )}
                      {app.running ? "Restart" : "Start"}
                    </Button>
                  )}
                  {app.installed && app.can_control && (
                    <Button
                      size="xs"
                      variant="ghost"
                      onClick={() => void handleViewLogs(app)}
                    >
                      <Terminal className="w-3 h-3" />
                      Logs
                    </Button>
                  )}
                  {app.installed && app.can_uninstall && (
                    <Button
                      size="xs"
                      variant="danger"
                      disabled={busyApp === app.id}
                      onClick={() => void handleUninstall(app)}
                    >
                      <Trash2 className="w-3 h-3" />
                    </Button>
                  )}
                </div>
              </div>
            </div>
          </Panel>
        ))}
      </div>

      {/* Service Logs Modal */}
      {logsModal && (
        <div className="fixed inset-0 z-50 bg-black/50 flex items-center justify-center p-4">
          <div className="w-full max-w-3xl bg-panel border border-line-strong rounded-md shadow-2xl overflow-hidden">
            <div className="px-4 py-3 border-b border-line flex items-center justify-between">
              <div className="flex items-center gap-2 text-xs font-mono font-semibold text-ink-1">
                <Terminal className="w-4 h-4 text-signal" />
                Service Logs — {logsModal.name}
              </div>
              <Button
                size="xs"
                variant="ghost"
                onClick={() => setLogsModal(null)}
              >
                Close
              </Button>
            </div>
            <div className="p-4 max-h-[70vh] overflow-y-auto">
              <CodeBlock label="Tail output" code={logsModal.logs} />
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
