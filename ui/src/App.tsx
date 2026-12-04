import { useCallback, useEffect, useState } from "react";
import type {
  Alert,
  AuthStatus,
  CreateDatasetRequest,
  CreatePoolRequest,
  DiskInfo,
  HardwareTokenStatus,
  NavTab,
  ProtocolStatus,
  SystemTelemetry,
  ZfsPool,
  ZfsSnapshot,
} from "./types/api";
import { api, subscribeEvents } from "./lib/api";
import { Layout } from "./components/Layout";
import { LoginGate } from "./components/LoginGate";
import { OverviewPage } from "./pages/OverviewPage";
import { StoragePage } from "./pages/StoragePage";
import { SharingPage } from "./pages/SharingPage";
import { AppsPage } from "./pages/AppsPage";
import { GitForgePage } from "./pages/GitForgePage";
import { KeyVaultPage } from "./pages/KeyVaultPage";
import { AgentMcpPage } from "./pages/AgentMcpPage";
import { AccessPage } from "./pages/AccessPage";
import { SystemBackupsPage } from "./pages/SystemBackupsPage";

interface ToastItem {
  id: number;
  tone: "info" | "success" | "warning" | "error";
  title: string;
  detail?: string;
}

const VALID_TABS: NavTab[] = ["overview", "storage", "sharing", "apps", "forge", "keyvault", "agent", "access", "system"];

function initialTabFromUrl(): NavTab {
  const q = new URLSearchParams(window.location.search).get("tab") as NavTab | null;
  return q && VALID_TABS.includes(q) ? q : "overview";
}

export function App() {
  const [authStatus, setAuthStatus] = useState<AuthStatus | null>(null);
  const [authLoading, setAuthLoading] = useState(true);
  const [activeTab, setActiveTab] = useState<NavTab>(initialTabFromUrl);
  const [telemetry, setTelemetry] = useState<SystemTelemetry | null>(null);
  const [disks, setDisks] = useState<DiskInfo[]>([]);
  const [pools, setPools] = useState<ZfsPool[]>([]);
  const [snapshots, setSnapshots] = useState<ZfsSnapshot[]>([]);
  const [protocols, setProtocols] = useState<ProtocolStatus | null>(null);
  const [keyvault, setKeyvault] = useState<HardwareTokenStatus | null>(null);
  const [alerts, setAlerts] = useState<Alert[]>([]);
  const [sseConnected, setSseConnected] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [toasts, setToasts] = useState<ToastItem[]>([]);

  const notify = useCallback(
    (
      tone: "info" | "success" | "warning" | "error",
      title: string,
      detail?: string
    ) => {
      const id = Date.now() + Math.floor(Math.random() * 1000);
      setToasts((prev) => [...prev.slice(-3), { id, tone, title, detail }]);
      window.setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, 5000);
    },
    []
  );

  const refreshAll = useCallback(async () => {
    setRefreshing(true);
    try {
      const [t, d, p, s, pr, kv, al] = await Promise.allSettled([
        api.getTelemetry(),
        api.getDisks(),
        api.getPools(),
        api.getSnapshots(),
        api.getProtocols(),
        api.getKeyVaultStatus(),
        api.getAlerts(),
      ]);
      if (t.status === "fulfilled") setTelemetry(t.value);
      if (d.status === "fulfilled") setDisks(d.value);
      if (p.status === "fulfilled") setPools(p.value);
      if (s.status === "fulfilled") setSnapshots(s.value);
      if (pr.status === "fulfilled") setProtocols(pr.value);
      if (kv.status === "fulfilled") setKeyvault(kv.value);
      if (al.status === "fulfilled") setAlerts(al.value);
    } finally {
      setRefreshing(false);
    }
  }, []);

  const checkAuth = useCallback(async () => {
    try {
      const st = await api.getAuthStatus();
      setAuthStatus(st);
    } catch {
      setAuthStatus(null);
    } finally {
      setAuthLoading(false);
    }
  }, []);

  useEffect(() => {
    void checkAuth();
  }, [checkAuth]);

  const isAuthed = Boolean(authStatus && (!authStatus.auth_enabled || authStatus.authenticated));

  useEffect(() => {
    if (!isAuthed) return;
    void refreshAll();
    const unsub = subscribeEvents({
      onTelemetry: (t) => setTelemetry(t),
      onAlert: (a) => {
        setAlerts((prev) => {
          const rest = prev.filter((x) => x.id !== a.id);
          return [a, ...rest].slice(0, 100);
        });
      },
      onStatusChange: (ok) => setSseConnected(ok),
    });
    const timer = window.setInterval(() => {
      void refreshAll();
    }, 30000);
    return () => {
      unsub();
      window.clearInterval(timer);
    };
  }, [refreshAll, isAuthed]);

  const handleLogout = async () => {
    try {
      await api.logout();
    } finally {
      await checkAuth();
    }
  };

  const handleDisableLegacy = async () => {
    try {
      const res = await api.disableLegacyProtocols();
      notify("success", "Legacy SMB/NFS Disabled", res.actions.join("; "));
      await refreshAll();
    } catch (e) {
      notify("error", "Failed to disable legacy protocols", String(e));
    }
  };

  const handleAckAlert = async (id: string) => {
    try {
      await api.ackAlert(id);
      setAlerts((prev) =>
        prev.map((a) => (a.id === id ? { ...a, acknowledged: true } : a))
      );
    } catch (e) {
      notify("error", "Acknowledge failed", String(e));
    }
  };

  const handleWipeDisk = async (device: string) => {
    try {
      const res = await api.wipeDisk(device);
      notify("success", `Wiped ${device}`, res.message);
      await refreshAll();
    } catch (e) {
      notify("error", `Failed to wipe ${device}`, String(e));
    }
  };

  const handleSmartTest = async (device: string, mode: "short" | "long") => {
    try {
      const res = await api.smartTestDisk(device, mode);
      notify("info", `SMART ${mode} test started on ${device}`, res.message);
    } catch (e) {
      notify("error", `SMART test failed on ${device}`, String(e));
    }
  };

  const handleCreatePool = async (req: CreatePoolRequest) => {
    try {
      const pool = await api.createPool(req);
      notify(
        "success",
        `ZFS Pool '${pool.name}' created`,
        pool.encrypted ? "Hardware-token AES-256-GCM encrypted" : "ONLINE"
      );
      await refreshAll();
    } catch (e) {
      notify("error", `Pool creation failed`, String(e));
      throw e;
    }
  };

  const handleDeletePool = async (name: string) => {
    try {
      await api.deletePool(name);
      notify("warning", `Destroyed pool '${name}'`);
      await refreshAll();
    } catch (e) {
      notify("error", `Failed to destroy pool '${name}'`, String(e));
    }
  };

  const handleScrubPool = async (name: string) => {
    try {
      const res = await api.scrubPool(name);
      notify("info", `Scrub started on '${name}'`, res.message);
      await refreshAll();
    } catch (e) {
      notify("error", `Scrub failed on '${name}'`, String(e));
    }
  };

  const handleCreateDataset = async (req: CreateDatasetRequest) => {
    try {
      const ds = await api.createDataset(req);
      notify("success", `Created dataset '${ds.name}'`, ds.mountpoint);
      await refreshAll();
    } catch (e) {
      notify("error", `Failed to create dataset`, String(e));
      throw e;
    }
  };

  const handleDeleteDataset = async (name: string) => {
    try {
      await api.deleteDataset(name);
      notify("warning", `Deleted dataset '${name}'`);
      await refreshAll();
    } catch (e) {
      notify("error", `Failed to delete dataset '${name}'`, String(e));
    }
  };

  const handleLockVolume = async (target: string) => {
    try {
      const res = await api.lockVolume(target);
      notify("info", `Locked '${target}'`, res.message);
      await refreshAll();
    } catch (e) {
      notify("error", `Failed to lock '${target}'`, String(e));
    }
  };

  const handleUnlockVolume = async (target: string) => {
    try {
      const res = await api.unlockVolume(target);
      notify("success", `Unlocked '${target}'`, res.message);
      await refreshAll();
    } catch (e) {
      notify("error", `Failed to unlock '${target}'`, String(e));
    }
  };

  const handleCreateSnapshot = async (dataset: string, snapName: string) => {
    try {
      const snap = await api.createSnapshot(dataset, snapName);
      notify("success", `Snapshot created`, snap.full_name);
      await refreshAll();
    } catch (e) {
      notify("error", `Snapshot creation failed`, String(e));
    }
  };

  const handleRollbackSnapshot = async (fullName: string) => {
    try {
      await api.rollbackSnapshot(fullName);
      notify("warning", `Rolled back snapshot`, fullName);
      await refreshAll();
    } catch (e) {
      notify("error", `Rollback failed`, String(e));
    }
  };

  const handleDeleteSnapshot = async (fullName: string) => {
    try {
      await api.deleteSnapshot(fullName);
      notify("info", `Deleted snapshot`, fullName);
      await refreshAll();
    } catch (e) {
      notify("error", `Delete snapshot failed`, String(e));
    }
  };

  if (authLoading) {
    return (
      <div className="min-h-screen bg-canvas text-ink-2 flex items-center justify-center font-mono text-xs">
        Connecting to ClusterNAS...
      </div>
    );
  }

  if (authStatus && authStatus.auth_enabled && !authStatus.authenticated) {
    return (
      <LoginGate
        status={authStatus}
        onAuthenticated={async () => {
          await checkAuth();
        }}
      />
    );
  }

  return (
    <Layout
      activeTab={activeTab}
      onSelectTab={setActiveTab}
      telemetry={telemetry}
      protocols={protocols}
      keyvault={keyvault}
      alerts={alerts}
      sseConnected={sseConnected}
      refreshing={refreshing}
      onRefresh={() => void refreshAll()}
      currentUser={authStatus?.user ?? null}
      onLogout={() => void handleLogout()}
    >
      {activeTab === "overview" && (
        <OverviewPage
          telemetry={telemetry}
          pools={pools}
          protocols={protocols}
          keyvault={keyvault}
          alerts={alerts}
          onNavigate={setActiveTab}
          onDisableLegacy={handleDisableLegacy}
          onAckAlert={handleAckAlert}
        />
      )}
      {activeTab === "storage" && (
        <StoragePage
          disks={disks}
          pools={pools}
          snapshots={snapshots}
          onWipeDisk={handleWipeDisk}
          onSmartTestDisk={handleSmartTest}
          onCreatePool={handleCreatePool}
          onDeletePool={handleDeletePool}
          onScrubPool={handleScrubPool}
          onCreateDataset={handleCreateDataset}
          onDeleteDataset={handleDeleteDataset}
          onLockVolume={handleLockVolume}
          onUnlockVolume={handleUnlockVolume}
          onCreateSnapshot={handleCreateSnapshot}
          onRollbackSnapshot={handleRollbackSnapshot}
          onDeleteSnapshot={handleDeleteSnapshot}
        />
      )}
      {activeTab === "sharing" && (
        <SharingPage
          protocols={protocols}
          pools={pools}
          hostname={telemetry?.hostname || window.location.hostname}
          onDisableLegacy={handleDisableLegacy}
          onNotify={notify}
          onRefreshGlobal={refreshAll}
        />
      )}
      {activeTab === "apps" && (
        <AppsPage onSelectTab={setActiveTab} onNotify={notify} />
      )}
      {activeTab === "forge" && (
        <GitForgePage onSelectTab={setActiveTab} onNotify={notify} />
      )}
      {activeTab === "keyvault" && (
        <KeyVaultPage
          keyvault={keyvault}
          onRefresh={refreshAll}
          onNotify={notify}
        />
      )}
      {activeTab === "agent" && (
        <AgentMcpPage
          hostname={telemetry?.hostname || window.location.hostname}
          onNotify={notify}
          onRefreshGlobal={refreshAll}
        />
      )}
      {activeTab === "access" && (
        <AccessPage
          currentUser={authStatus?.user ?? null}
          onNotify={notify}
        />
      )}
      {activeTab === "system" && (
        <SystemBackupsPage
          alerts={alerts}
          hostname={telemetry?.hostname || window.location.hostname}
          onAckAlert={handleAckAlert}
          onRefreshGlobal={refreshAll}
          onNotify={notify}
        />
      )}

      {/* Toast Stack */}
      <div className="fixed bottom-4 right-4 z-50 space-y-2 max-w-sm">
        {toasts.map((t) => (
          <div
            key={t.id}
            className={`px-3.5 py-2.5 rounded-lg border shadow-xl text-xs backdrop-blur ${
              t.tone === "error"
                ? "bg-crit-bg border-crit-border text-crit-fg"
                : t.tone === "warning"
                ? "bg-warn-bg border-warn-border text-warn-fg"
                : t.tone === "success"
                ? "bg-ok-bg border-ok-border text-ok-fg"
                : "bg-surface border-signal-border text-ink-1"
            }`}
          >
            <div className="font-semibold">{t.title}</div>
            {t.detail && (
              <div className="text-[11px] opacity-80 mt-0.5 break-words">
                {t.detail}
              </div>
            )}
          </div>
        ))}
      </div>
    </Layout>
  );
}

export default App;
