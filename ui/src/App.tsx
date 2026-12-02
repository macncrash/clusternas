import { useCallback, useEffect, useState } from "react";
import type {
  Alert,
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
import { OverviewPage } from "./pages/OverviewPage";
import { StoragePage } from "./pages/StoragePage";
import { SharingPage } from "./pages/SharingPage";
import { KeyVaultPage } from "./pages/KeyVaultPage";
import { AgentMcpPage } from "./pages/AgentMcpPage";
import { SystemBackupsPage } from "./pages/SystemBackupsPage";

interface ToastItem {
  id: number;
  tone: "info" | "success" | "warning" | "error";
  title: string;
  detail?: string;
}

const VALID_TABS: NavTab[] = ["overview", "storage", "sharing", "keyvault", "agent", "system"];

function initialTabFromUrl(): NavTab {
  const q = new URLSearchParams(window.location.search).get("tab") as NavTab | null;
  return q && VALID_TABS.includes(q) ? q : "overview";
}

export function App() {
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

  useEffect(() => {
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
  }, [refreshAll]);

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
                ? "bg-rose-950/90 border-rose-500/50 text-rose-100"
                : t.tone === "warning"
                ? "bg-amber-950/90 border-amber-500/50 text-amber-100"
                : t.tone === "success"
                ? "bg-emerald-950/90 border-emerald-500/50 text-emerald-100"
                : "bg-[#111827]/95 border-cyan-500/40 text-slate-100"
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
