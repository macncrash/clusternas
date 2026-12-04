import { useEffect, useState } from "react";
import {
  Activity,
  AlertTriangle,
  Cpu,
  Dices,
  Download,
  HardDrive,
  KeyRound,
  Lock,
  Radio,
  RefreshCw,
  Shield,
  ShieldCheck,
  Terminal,
  Unlock,
  Usb,
} from "lucide-react";
import type {
  BootMigrationPlan,
  EntropyPassphraseResponse,
  EntropyStatus,
  HardwareTokenStatus,
} from "../types/api";
import { api } from "../lib/api";
import {
  downloadTextFile,
  formatBackendLabel,
  formatRelativeTime,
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

export function KeyVaultPage({
  keyvault,
  onRefresh,
  onNotify,
}: {
  keyvault: HardwareTokenStatus | null;
  onRefresh: () => Promise<void>;
  onNotify: (
    tone: "info" | "success" | "warning" | "error",
    title: string,
    detail?: string
  ) => void;
}) {
  const [enrollingTpm, setEnrollingTpm] = useState(false);
  const [enrollingUsb, setEnrollingUsb] = useState(false);
  const [usbDevice, setUsbDevice] = useState("");
  const [usbPassphrase, setUsbPassphrase] = useState("");
  const [combineWithTpm2, setCombineWithTpm2] = useState(true);
  const [recoveryKeyHex, setRecoveryKeyHex] = useState<string | null>(null);
  const [busyTarget, setBusyTarget] = useState<string | null>(null);

  const [migrationPlan, setMigrationPlan] = useState<BootMigrationPlan | null>(
    null
  );
  const [loadingPlan, setLoadingPlan] = useState(false);

  const [kitPassphrase, setKitPassphrase] = useState("");
  const [exportingKit, setExportingKit] = useState(false);

  // Entropy Wall (urandom.ssh + urandom.ai) & Post-Quantum OpenSSH
  const [entropy, setEntropy] = useState<EntropyStatus | null>(null);
  const [loadingEntropy, setLoadingEntropy] = useState(false);
  const [reseedingKernel, setReseedingKernel] = useState(false);
  const [hardeningSsh, setHardeningSsh] = useState(false);
  const [passphraseWords, setPassphraseWords] = useState(6);
  const [generatingPassphrase, setGeneratingPassphrase] = useState(false);
  const [generatedPassphrase, setGeneratedPassphrase] =
    useState<EntropyPassphraseResponse | null>(null);

  const loadMigrationPlan = async () => {
    setLoadingPlan(true);
    try {
      const plan = await api.getBootMigrationPlan();
      setMigrationPlan(plan);
    } catch (e) {
      onNotify("error", "Failed to load GELI boot migration plan", String(e));
    } finally {
      setLoadingPlan(false);
    }
  };

  const loadEntropyStatus = async (silent = false) => {
    setLoadingEntropy(true);
    try {
      const st = await api.getEntropyStatus();
      setEntropy(st);
    } catch (e) {
      if (!silent) {
        onNotify("error", "Entropy wall health check failed", String(e));
      }
    } finally {
      setLoadingEntropy(false);
    }
  };

  useEffect(() => {
    void loadMigrationPlan();
    void loadEntropyStatus(true);
  }, []);

  useEffect(() => {
    if (!usbDevice && keyvault?.usb_tokens) {
      const firstBlock = keyvault.usb_tokens.find((t) => t.block_device);
      if (firstBlock?.block_device) {
        setUsbDevice(firstBlock.block_device);
      }
    }
  }, [keyvault, usbDevice]);

  const handleEnrollTpm2 = async () => {
    setEnrollingTpm(true);
    try {
      const res = await api.enrollTpm2();
      setRecoveryKeyHex(res.recovery_key_hex);
      onNotify("success", "TPM 2.0 Sealed", res.message);
      await onRefresh();
    } catch (e) {
      onNotify("error", "TPM 2.0 enrollment failed", String(e));
    } finally {
      setEnrollingTpm(false);
    }
  };

  const handleEnrollUsb = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!usbDevice.trim() || usbPassphrase.length < 8) {
      onNotify(
        "warning",
        "USB device and 8+ char recovery passphrase required"
      );
      return;
    }
    setEnrollingUsb(true);
    try {
      const res = await api.enrollUsb({
        block_device: usbDevice.trim(),
        recovery_passphrase: usbPassphrase,
        combine_with_tpm2: combineWithTpm2,
      });
      setRecoveryKeyHex(res.recovery_key_hex);
      setUsbPassphrase("");
      onNotify("success", "USB Hardware Token Enrolled", res.message);
      await Promise.all([onRefresh(), loadMigrationPlan()]);
    } catch (e) {
      onNotify("error", "USB enrollment failed", String(e));
    } finally {
      setEnrollingUsb(false);
    }
  };

  const handleToggleVolume = async (target: string, unlocked: boolean) => {
    setBusyTarget(target);
    try {
      const res = unlocked
        ? await api.lockVolume(target)
        : await api.unlockVolume(target);
      onNotify(
        "success",
        unlocked ? `Locked ${target}` : `Unlocked ${target}`,
        res.message
      );
      await onRefresh();
    } catch (e) {
      onNotify("error", `Volume operation failed on ${target}`, String(e));
    } finally {
      setBusyTarget(null);
    }
  };

  const handleExportRecoveryKit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (kitPassphrase.length < 8) {
      onNotify("warning", "Passphrase must be at least 8 characters");
      return;
    }
    setExportingKit(true);
    try {
      const res = await api.exportRecoveryKit(kitPassphrase);
      downloadTextFile(res.filename, res.kit_json, "application/json");
      setKitPassphrase("");
      onNotify("success", `Downloaded ${res.filename}`);
    } catch (e) {
      onNotify("error", "Recovery kit export failed", String(e));
    } finally {
      setExportingKit(false);
    }
  };

  const handleReseedKernel = async () => {
    setReseedingKernel(true);
    try {
      const res = await api.reseedKernelEntropy();
      onNotify("success", "FreeBSD /dev/random Reseeded", res.message);
      await loadEntropyStatus(true);
    } catch (e) {
      onNotify("error", "Kernel entropy reseed failed", String(e));
    } finally {
      setReseedingKernel(false);
    }
  };

  const handleHardenSsh = async () => {
    setHardeningSsh(true);
    try {
      const res = await api.hardenSshPq();
      onNotify("success", "OpenSSH Post-Quantum Profile Applied", res.message);
      await loadEntropyStatus(true);
    } catch (e) {
      onNotify("error", "OpenSSH hardening failed", String(e));
    } finally {
      setHardeningSsh(false);
    }
  };

  const handleGeneratePassphrase = async () => {
    setGeneratingPassphrase(true);
    try {
      const res = await api.generateEntropyPassphrase(passphraseWords);
      setGeneratedPassphrase(res);
      onNotify(
        "success",
        `Generated ${res.words}-word Diceware passphrase (${res.bits} bits)`
      );
    } catch (e) {
      onNotify("error", "Diceware generation failed", String(e));
    } finally {
      setGeneratingPassphrase(false);
    }
  };

  const usbTokens = keyvault?.usb_tokens ?? [];
  const enrolledVolumes = keyvault?.enrolled_volumes ?? [];

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-ink-1 tracking-tight">
            Hardware Token Key Vault
          </h1>
          <p className="text-xs text-ink-2">
            TPM 2.0 hardware sealing, USB key token custody, OpenZFS AES-256-GCM
            volume locks, and FreeBSD GELI boot migration
          </p>
        </div>
        <Badge tone={keyvault?.vault_unlocked ? "emerald" : "amber"} dot>
          {keyvault?.vault_unlocked ? "VAULT UNLOCKED" : "VAULT LOCKED"} ·{" "}
          {keyvault
            ? formatBackendLabel(keyvault.active_vault_backend)
            : "Loading"}
        </Badge>
      </div>

      {/* Recovery Key Banner (shown right after enrollment) */}
      {recoveryKeyHex && (
        <Panel className="border-warn-border bg-warn-bg">
          <div className="p-4 space-y-2.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-warn-fg text-xs font-semibold">
                <AlertTriangle className="w-4 h-4" />
                Save Emergency Recovery Key Immediately (Shown Once)
              </div>
              <div className="flex items-center gap-2">
                <CopyButton value={recoveryKeyHex} label="Copy Hex Key" />
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => setRecoveryKeyHex(null)}
                >
                  Dismiss
                </Button>
              </div>
            </div>
            <div className="p-3 rounded bg-well border border-warn-border font-mono text-xs text-warn-fg break-all">
              {recoveryKeyHex}
            </div>
          </div>
        </Panel>
      )}

      {/* Row 1: TPM 2.0 + USB Hardware Token Enrollment */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
        {/* TPM 2.0 Panel */}
        <Panel>
          <PanelHeader
            title="TPM 2.0 Hardware Security Module"
            subtitle="PCR-bound sealing for unattended encrypted boot & ZFS unlock"
            icon={<Cpu className="w-4 h-4" />}
            action={
              <Badge
                tone={
                  keyvault?.tpm2_sealed
                    ? "emerald"
                    : keyvault?.tpm2_present
                    ? "cyan"
                    : "neutral"
                }
                dot
              >
                {keyvault?.tpm2_sealed
                  ? "SEALED"
                  : keyvault?.tpm2_present
                  ? "DETECTED"
                  : "NOT PRESENT"}
              </Badge>
            }
          />
          <div className="p-4 space-y-4">
            <div className="grid grid-cols-2 gap-3 text-xs font-mono">
              <div className="p-3 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase">
                  Device Node
                </div>
                <div className="text-ink-1 mt-1">
                  {keyvault?.tpm2_device || "/dev/tpm0 (none)"}
                </div>
              </div>
              <div className="p-3 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase">
                  Vault Backend
                </div>
                <div className="text-signal mt-1">
                  {keyvault
                    ? formatBackendLabel(keyvault.active_vault_backend)
                    : "—"}
                </div>
              </div>
            </div>

            <p className="text-xs text-ink-2 leading-relaxed">
              Enrolling TPM 2.0 generates a 256-bit vault master key sealed
              inside the motherboard TPM. For dual-custody security, combine TPM
              2.0 with a removable USB Hardware Token.
            </p>

            <div className="flex items-center justify-between pt-1">
              <span className="text-[11px] font-mono text-ink-3">
                {keyvault?.tpm2_sealed
                  ? "Master key is sealed to TPM 2.0"
                  : "Ready to initialize TPM 2.0 key sealing"}
              </span>
              <Button
                variant="primary"
                size="md"
                disabled={enrollingTpm || !keyvault?.tpm2_present}
                onClick={handleEnrollTpm2}
              >
                <ShieldCheck className="w-4 h-4" />
                {enrollingTpm ? "Sealing..." : "Enroll TPM 2.0"}
              </Button>
            </div>
          </div>
        </Panel>

        {/* USB Hardware Token List & Wizard */}
        <Panel>
          <PanelHeader
            title="USB Hardware Tokens"
            subtitle="Dedicated USB key media & FIDO2/PIV hardware detectors"
            icon={<Usb className="w-4 h-4" />}
            action={
              <Badge tone="cyan">{usbTokens.length} DETECTED</Badge>
            }
          />
          <div className="p-4 space-y-4">
            {usbTokens.length === 0 ? (
              <div className="p-3 rounded bg-well border border-line text-xs text-ink-2">
                No USB tokens detected via usbconfig/geom. Insert a USB key
                drive and refresh.
              </div>
            ) : (
              <div className="space-y-2 max-h-40 overflow-y-auto">
                {usbTokens.map((t) => (
                  <div
                    key={`${t.ugen}-${t.vendor_id}-${t.product_id}`}
                    onClick={() => {
                      if (t.block_device) setUsbDevice(t.block_device);
                    }}
                    className={`p-2.5 rounded bg-well border flex items-center justify-between gap-2 text-xs cursor-pointer transition-colors ${
                      usbDevice && usbDevice === t.block_device
                        ? "border-signal-border"
                        : "border-line hover:border-line-strong"
                    }`}
                  >
                    <div className="min-w-0">
                      <div className="font-mono font-semibold text-ink-1 truncate">
                        {t.vendor} {t.product}
                      </div>
                      <div className="font-mono text-[11px] text-ink-2">
                        {t.ugen} · {t.vendor_id}:{t.product_id}
                        {t.block_device ? ` · /dev/${t.block_device}` : ""}
                      </div>
                    </div>
                    <Badge tone={t.enrolled ? "emerald" : "neutral"}>
                      {t.enrolled ? "ENROLLED" : t.token_kind}
                    </Badge>
                  </div>
                ))}
              </div>
            )}

            {/* Enroll USB Wizard Form */}
            <form
              onSubmit={handleEnrollUsb}
              className="space-y-2.5 pt-3 border-t border-line"
            >
              <div className="text-[11px] font-mono uppercase text-ink-2">
                Enroll USB Hardware Token Wizard
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                <input
                  type="text"
                  required
                  value={usbDevice}
                  onChange={(e) => setUsbDevice(e.target.value)}
                  placeholder="Block device (e.g. da0)"
                  className="bg-well border border-line rounded px-3 py-2 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                />
                <input
                  type="password"
                  required
                  minLength={8}
                  value={usbPassphrase}
                  onChange={(e) => setUsbPassphrase(e.target.value)}
                  placeholder="Recovery passphrase (8+ chars)"
                  className="bg-well border border-line rounded px-3 py-2 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                />
              </div>
              <div className="flex items-center justify-between gap-2">
                <label className="flex items-center gap-2 text-xs text-ink-2 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={combineWithTpm2}
                    onChange={(e) => setCombineWithTpm2(e.target.checked)}
                    className="accent-signal"
                  />
                  Combine with TPM 2.0 (dual-factor)
                </label>
                <Button
                  type="submit"
                  variant="primary"
                  size="sm"
                  disabled={enrollingUsb || !usbDevice.trim()}
                >
                  <KeyRound className="w-3.5 h-3.5" />
                  {enrollingUsb ? "Enrolling..." : "Enroll USB Token"}
                </Button>
              </div>
            </form>
          </div>
        </Panel>
      </div>

      {/* Row 2: Enrolled Volume Keys Table */}
      <Panel>
        <PanelHeader
          title="Enrolled Volume Keys"
          subtitle="OpenZFS datasets, pools, and GELI providers managed by ClusterNAS Key Vault"
          icon={<KeyRound className="w-4 h-4" />}
        />
        {enrolledVolumes.length === 0 ? (
          <EmptyState
            title="No enrolled encrypted volumes yet"
            description="Create an encrypted ZFS pool or dataset in Storage to automatically bind its key here."
          />
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left border-collapse">
              <thead>
                <tr className="border-b border-line text-[10px] font-mono uppercase text-ink-3">
                  <th className="py-2.5 px-4">Target Volume</th>
                  <th className="py-2.5 px-3">Kind</th>
                  <th className="py-2.5 px-3">Key ID</th>
                  <th className="py-2.5 px-3">Custody Backend</th>
                  <th className="py-2.5 px-3">Enrolled</th>
                  <th className="py-2.5 px-3">State</th>
                  <th className="py-2.5 px-4 text-right">Action</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line/70 text-xs font-mono">
                {enrolledVolumes.map((vol) => (
                  <tr key={vol.key_id} className="hover:bg-well/50">
                    <td className="py-2.5 px-4 font-semibold text-ink-1">
                      {vol.target}
                    </td>
                    <td className="py-2.5 px-3 text-ink-2">{vol.kind}</td>
                    <td className="py-2.5 px-3 text-ink-2">
                      {vol.key_id.slice(0, 12)}
                    </td>
                    <td className="py-2.5 px-3 text-signal">
                      {formatBackendLabel(vol.backend)}
                    </td>
                    <td className="py-2.5 px-3 text-ink-2">
                      {formatRelativeTime(vol.enrolled_at)}
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone={vol.unlocked ? "emerald" : "amber"} dot>
                        {vol.unlocked ? "UNLOCKED" : "LOCKED"}
                      </Badge>
                    </td>
                    <td className="py-2.5 px-4 text-right">
                      <Button
                        size="xs"
                        variant={vol.unlocked ? "secondary" : "emerald"}
                        disabled={busyTarget === vol.target}
                        onClick={() =>
                          handleToggleVolume(vol.target, vol.unlocked)
                        }
                      >
                        {vol.unlocked ? (
                          <>
                            <Lock className="w-3 h-3" /> Lock
                          </>
                        ) : (
                          <>
                            <Unlock className="w-3 h-3" /> Unlock
                          </>
                        )}
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      {/* Row 3: Boot Disk GELI Migration Plan + Emergency Recovery Kit */}
      <div className="grid grid-cols-1 lg:grid-cols-3 gap-5">
        {/* GELI Boot Migration Plan */}
        <Panel className="lg:col-span-2">
          <PanelHeader
            title="Boot Disk GELI Hardware-Key Migration Plan"
            subtitle={`Provider: ${
              keyvault?.boot_geli.provider ||
              migrationPlan?.provider ||
              "nda1p3.eli"
            } · ${keyvault?.boot_geli.algorithm || "AES-XTS"} ${
              keyvault?.boot_geli.key_length
                ? `${keyvault.boot_geli.key_length}-bit`
                : ""
            }`}
            icon={<HardDrive className="w-4 h-4" />}
            action={
              <div className="flex items-center gap-2">
                <Badge
                  tone={
                    keyvault?.boot_geli.usb_boot_key_enrolled
                      ? "emerald"
                      : migrationPlan?.ready_to_execute
                      ? "cyan"
                      : "amber"
                  }
                >
                  {keyvault?.boot_geli.usb_boot_key_enrolled
                    ? "USB BOOT KEY ENROLLED"
                    : migrationPlan?.ready_to_execute
                    ? "READY TO EXECUTE"
                    : "PRE-FLIGHT"}
                </Badge>
                <Button
                  size="xs"
                  variant="secondary"
                  onClick={loadMigrationPlan}
                  disabled={loadingPlan}
                >
                  <RefreshCw
                    className={`w-3 h-3 ${loadingPlan ? "animate-spin" : ""}`}
                  />
                  Refresh Plan
                </Button>
              </div>
            }
          />
          <div className="p-4 space-y-3.5">
            {keyvault?.boot_geli.notes && (
              <p className="text-xs text-ink-2">
                {keyvault.boot_geli.notes}
              </p>
            )}

            {migrationPlan && (
              <>
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5 text-xs font-mono">
                  <div className="p-2.5 rounded bg-well border border-line">
                    <div className="text-[10px] text-ink-3 uppercase">
                      GELI Provider
                    </div>
                    <div className="text-signal mt-0.5">
                      {migrationPlan.provider || "nda1p3.eli"}
                    </div>
                  </div>
                  <div className="p-2.5 rounded bg-well border border-line">
                    <div className="text-[10px] text-ink-3 uppercase">
                      Target USB Key
                    </div>
                    <div className="text-ink-1 mt-0.5">
                      {migrationPlan.usb_device || "Not attached"}
                    </div>
                  </div>
                  <div className="p-2.5 rounded bg-well border border-line">
                    <div className="text-[10px] text-ink-3 uppercase">
                      Metadata Backup
                    </div>
                    <div className="text-ink-1 truncate mt-0.5">
                      {migrationPlan.backup_path}
                    </div>
                  </div>
                </div>

                {migrationPlan.warnings.length > 0 && (
                  <div className="p-3 rounded bg-warn-bg border border-warn-border space-y-1">
                    {migrationPlan.warnings.map((w, idx) => (
                      <div
                        key={idx}
                        className="flex items-start gap-2 text-xs text-warn-fg"
                      >
                        <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5 text-warn-fg" />
                        <span>{w}</span>
                      </div>
                    ))}
                  </div>
                )}

                {migrationPlan.commands_preview.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="flex items-center gap-1.5 text-[11px] font-mono uppercase text-ink-2">
                      <Terminal className="w-3.5 h-3.5 text-signal" />
                      Migration Commands Preview
                    </div>
                    <CodeBlock
                      label="FreeBSD GELI Migration Runbook"
                      code={migrationPlan.commands_preview.join("\n")}
                    />
                  </div>
                )}
              </>
            )}
          </div>
        </Panel>

        {/* Emergency Recovery Kit Export */}
        <Panel>
          <PanelHeader
            title="Emergency Recovery Kit"
            subtitle="Argon2 + AES-256-GCM encrypted offline key bundle"
            icon={<Download className="w-4 h-4" />}
          />
          <form onSubmit={handleExportRecoveryKit} className="p-4 space-y-3.5">
            <p className="text-xs text-ink-2 leading-relaxed">
              Export an offline encrypted recovery bundle containing wrapped
              volume keys and GELI metadata backups. Store this file on an
              air-gapped drive or password vault.
            </p>
            <div>
              <label className="block text-[11px] font-mono uppercase text-ink-2 mb-1.5">
                Encryption Passphrase
              </label>
              <input
                type="password"
                required
                minLength={8}
                value={kitPassphrase}
                onChange={(e) => setKitPassphrase(e.target.value)}
                placeholder="Minimum 8 characters"
                className="w-full bg-well border border-line rounded px-3 py-2 text-xs font-mono text-ink-1 outline-none focus:border-signal"
              />
            </div>
            <Button
              type="submit"
              variant="primary"
              size="md"
              className="w-full"
              disabled={exportingKit || kitPassphrase.length < 8}
            >
              <Download className="w-4 h-4" />
              {exportingKit
                ? "Encrypting Kit..."
                : "Export Encrypted Recovery Kit"}
            </Button>
          </form>
        </Panel>
      </div>

      {/* Row 4: Entropy Wall (urandom.ssh + urandom.ai) & Post-Quantum OpenSSH */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
        {/* Local Entropy Wall */}
        <Panel>
          <PanelHeader
            title="Entropy Wall (urandom.ssh + urandom.ai)"
            subtitle="SP 800-90B health-gated Hash_DRBG mixing OS + CPU jitter + RDSEED + TPM 2.0"
            icon={<Radio className="w-4 h-4" />}
            action={
              <div className="flex items-center gap-2">
                <Badge
                  tone={
                    entropy?.health.rct_passed && entropy?.health.apt_passed
                      ? "emerald"
                      : entropy?.urandom_devd_installed
                      ? "amber"
                      : "neutral"
                  }
                  dot
                >
                  {entropy?.health.rct_passed && entropy?.health.apt_passed
                    ? "SP 800-90B PASS"
                    : entropy?.urandom_devd_installed
                    ? "CHECK PENDING"
                    : "UNAVAILABLE"}
                </Badge>
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => void loadEntropyStatus()}
                  disabled={loadingEntropy}
                >
                  <RefreshCw
                    className={`w-3.5 h-3.5 ${loadingEntropy ? "animate-spin" : ""}`}
                  />
                  Check
                </Button>
              </div>
            }
          />
          <div className="p-4 space-y-4">
            <div className="grid grid-cols-2 sm:grid-cols-3 gap-2.5 text-xs font-mono">
              <div className="p-2.5 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase">
                  Unix Socket
                </div>
                <div className="mt-1 flex items-center gap-1.5">
                  <span
                    className={
                      entropy?.socket_streaming
                        ? "text-ok-fg font-semibold"
                        : "text-ink-2"
                    }
                  >
                    {entropy?.socket_streaming ? "STREAMING" : "OFFLINE"}
                  </span>
                </div>
                <div className="text-[10px] text-ink-3 truncate mt-0.5">
                  {entropy?.socket_path || "/var/run/urandom.ai.sock"}
                </div>
              </div>

              <div className="p-2.5 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase">
                  urandom.ai PQC
                </div>
                <div className="mt-1">
                  <span
                    className={
                      entropy?.urandom_server_running
                        ? "text-ok-fg font-semibold"
                        : "text-ink-2"
                    }
                  >
                    {entropy?.urandom_server_running ? "ONLINE :8787" : "STOPPED"}
                  </span>
                </div>
                <div className="text-[10px] text-ink-3 truncate mt-0.5">
                  Loopback OPRF + PQC
                </div>
              </div>

              <div className="p-2.5 rounded bg-well border border-line col-span-2 sm:col-span-1">
                <div className="text-[10px] text-ink-3 uppercase">
                  Bit Balance
                </div>
                <div className="text-ink-1 font-semibold mt-1">
                  {entropy?.health.ones_fraction != null
                    ? `${(entropy.health.ones_fraction * 100).toFixed(2)}% 1s`
                    : "—"}
                </div>
                <div className="text-[10px] text-ink-3 mt-0.5">
                  {entropy?.health.samples
                    ? `${entropy.health.samples} samples`
                    : "RCT + APT"}
                </div>
              </div>
            </div>

            {/* Active Sources */}
            <div className="space-y-2">
              <div className="flex items-center justify-between text-[11px] font-mono uppercase text-ink-2">
                <span>Active Entropy Wall Sources</span>
                <span className="text-ink-3">
                  Key Vault Mixing:{" "}
                  <strong
                    className={
                      entropy?.keyvault_mixing_active
                        ? "text-ok-fg"
                        : "text-ink-2"
                    }
                  >
                    {entropy?.keyvault_mixing_active ? "ACTIVE" : "FALLBACK"}
                  </strong>
                </span>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {(entropy?.health.sources ?? []).length > 0 ? (
                  entropy!.health.sources.map((src) => (
                    <Badge key={src} tone="neutral">
                      {src === "local-cmd" && entropy?.tpm2_entropy_mixing
                        ? "tpm2-getrandom (/dev/tpm0)"
                        : src}
                    </Badge>
                  ))
                ) : (
                  <span className="text-xs text-ink-3 font-mono">
                    {entropy?.health.error || "Run health check to query sources"}
                  </span>
                )}
              </div>
              {entropy?.kernel_random_sources && (
                <div className="text-[11px] font-mono text-ink-3">
                  FreeBSD Fortuna sources:{" "}
                  <span className="text-ink-2">
                    {entropy.kernel_random_sources}
                  </span>
                </div>
              )}
            </div>

            {/* Kernel Reseed + Diceware Generator */}
            <div className="pt-3 border-t border-line space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={reseedingKernel || !entropy?.urandom_devd_installed}
                  onClick={handleReseedKernel}
                >
                  <Activity className="w-3.5 h-3.5" />
                  {reseedingKernel
                    ? "Feeding 512 bits..."
                    : "Reseed /dev/random (512-bit)"}
                </Button>

                <div className="flex items-center gap-1.5">
                  <select
                    value={passphraseWords}
                    onChange={(e) => setPassphraseWords(Number(e.target.value))}
                    className="bg-well border border-line rounded px-2 py-1 text-xs font-mono text-ink-1 outline-none focus:border-signal"
                  >
                    <option value={5}>5 words</option>
                    <option value={6}>6 words</option>
                    <option value={8}>8 words</option>
                    <option value={10}>10 words</option>
                  </select>
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={
                      generatingPassphrase || !entropy?.urandom_devd_installed
                    }
                    onClick={handleGeneratePassphrase}
                  >
                    <Dices className="w-3.5 h-3.5" />
                    {generatingPassphrase ? "Drawing..." : "Diceware"}
                  </Button>
                </div>
              </div>

              {generatedPassphrase && (
                <div className="p-3 rounded bg-well border border-signal-border space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[10px] font-mono uppercase text-ink-2">
                      EFF Large Wordlist · {generatedPassphrase.words} words ·{" "}
                      {generatedPassphrase.bits} bits
                    </span>
                    <div className="flex items-center gap-1.5">
                      <CopyButton
                        value={generatedPassphrase.passphrase}
                        label="Copy"
                      />
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() => {
                          setKitPassphrase(generatedPassphrase.passphrase);
                          onNotify(
                            "info",
                            "Loaded into Recovery Kit passphrase field"
                          );
                        }}
                      >
                        Use for Kit
                      </Button>
                    </div>
                  </div>
                  <div className="font-mono text-xs text-ink-1 break-all select-all">
                    {generatedPassphrase.passphrase}
                  </div>
                </div>
              )}
            </div>
          </div>
        </Panel>

        {/* Post-Quantum OpenSSH Hardening */}
        <Panel>
          <PanelHeader
            title="Post-Quantum OpenSSH Posture"
            subtitle="ML-KEM-768 / sntrup761 hybrid KEX, AEAD ciphers, EtM MACs & 512M/1h rekeying"
            icon={<Shield className="w-4 h-4" />}
            action={
              <Badge
                tone={
                  entropy?.ssh_pq.hardening_profile_installed &&
                  entropy?.ssh_pq.rekey_limit_enforced &&
                  entropy?.ssh_pq.legacy_nist_curves_removed
                    ? "emerald"
                    : "amber"
                }
                dot
              >
                {entropy?.ssh_pq.hardening_profile_installed &&
                entropy?.ssh_pq.rekey_limit_enforced
                  ? "PQ HARDENED"
                  : "DEFAULT SSHD"}
              </Badge>
            }
          />
          <div className="p-4 space-y-4">
            <div className="grid grid-cols-3 gap-2.5 text-xs font-mono">
              <div className="p-2.5 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase">PQ Hybrid</div>
                <div
                  className={`mt-1 font-semibold ${
                    entropy?.ssh_pq.pq_kex_preferred
                      ? "text-ok-fg"
                      : "text-warn-fg"
                  }`}
                >
                  {entropy?.ssh_pq.pq_kex_preferred ? "ML-KEM-768" : "LEGACY"}
                </div>
              </div>
              <div className="p-2.5 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase">
                  RekeyLimit
                </div>
                <div
                  className={`mt-1 font-semibold ${
                    entropy?.ssh_pq.rekey_limit_enforced
                      ? "text-ok-fg"
                      : "text-warn-fg"
                  }`}
                >
                  {entropy?.ssh_pq.rekey_limit || "—"}
                </div>
              </div>
              <div className="p-2.5 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase">
                  NIST Curves
                </div>
                <div
                  className={`mt-1 font-semibold ${
                    entropy?.ssh_pq.legacy_nist_curves_removed
                      ? "text-ok-fg"
                      : "text-warn-fg"
                  }`}
                >
                  {entropy?.ssh_pq.legacy_nist_curves_removed
                    ? "REMOVED"
                    : "ALLOWED"}
                </div>
              </div>
            </div>

            <div className="space-y-2 text-[11px] font-mono">
              <div className="p-2.5 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase mb-1">
                  Active KexAlgorithms
                </div>
                <div className="text-ink-2 break-all leading-relaxed">
                  {(entropy?.ssh_pq.kex_algorithms ?? []).join(", ") || "—"}
                </div>
              </div>
              <div className="p-2.5 rounded bg-well border border-line">
                <div className="text-[10px] text-ink-3 uppercase mb-1">
                  Active Ciphers &amp; MACs
                </div>
                <div className="text-ink-2 break-all leading-relaxed">
                  {(entropy?.ssh_pq.ciphers ?? []).slice(0, 3).join(", ") || "—"}
                  {entropy?.ssh_pq.macs?.length
                    ? ` · ${entropy.ssh_pq.macs.slice(0, 2).join(", ")}`
                    : ""}
                </div>
              </div>
            </div>

            <div className="flex items-center justify-between gap-3 pt-1">
              <span className="text-[11px] text-ink-2">
                Validates with <code className="font-mono text-ink-1">sshd -t</code>{" "}
                before reloading (zero lockout).
              </span>
              <Button
                variant="primary"
                size="md"
                disabled={hardeningSsh}
                onClick={handleHardenSsh}
              >
                <ShieldCheck className="w-4 h-4" />
                {hardeningSsh
                  ? "Hardening..."
                  : entropy?.ssh_pq.hardening_profile_installed
                  ? "Re-Apply PQ Profile"
                  : "Harden OpenSSH PQ KEX"}
              </Button>
            </div>
          </div>
        </Panel>
      </div>
    </div>
  );
}
