import React, { useState } from "react";
import { Check, Copy, X, AlertTriangle, CheckCircle2, Info, XCircle } from "lucide-react";
import { copyToClipboard } from "../lib/format";

export type Tone = "neutral" | "cyan" | "emerald" | "amber" | "rose";

const badgeStyles: Record<Tone, string> = {
  neutral: "bg-slate-800/70 text-slate-300 border-slate-700/70",
  cyan: "bg-cyan-500/10 text-cyan-300 border-cyan-500/30",
  emerald: "bg-emerald-500/10 text-emerald-300 border-emerald-500/30",
  amber: "bg-amber-500/10 text-amber-300 border-amber-500/30",
  rose: "bg-rose-500/10 text-rose-300 border-rose-500/30",
};

const dotStyles: Record<Tone, string> = {
  neutral: "bg-slate-400",
  cyan: "bg-cyan-400",
  emerald: "bg-emerald-400",
  amber: "bg-amber-400",
  rose: "bg-rose-400",
};

export function Badge({
  children,
  tone = "neutral",
  dot = false,
  className = "",
}: {
  children: React.ReactNode;
  tone?: Tone;
  dot?: boolean;
  className?: string;
}) {
  return (
    <span
      className={`inline-flex items-center gap-1.5 px-2 py-0.5 text-[11px] font-mono font-medium border rounded ${badgeStyles[tone]} ${className}`}
    >
      {dot && <span className={`w-1.5 h-1.5 rounded-full ${dotStyles[tone]}`} />}
      {children}
    </span>
  );
}

export function Panel({
  children,
  className = "",
}: {
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <div className={`bg-[#0f141d] border border-[#1b2432] rounded-md ${className}`}>
      {children}
    </div>
  );
}

export function PanelHeader({
  title,
  subtitle,
  action,
  icon,
}: {
  title: string;
  subtitle?: string;
  action?: React.ReactNode;
  icon?: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-3 px-4 py-3 border-b border-[#1b2432]">
      <div className="flex items-center gap-2.5 min-w-0">
        {icon && <span className="text-cyan-400 shrink-0">{icon}</span>}
        <div className="min-w-0">
          <h2 className="text-sm font-semibold text-slate-100 tracking-tight truncate">
            {title}
          </h2>
          {subtitle && (
            <p className="text-xs text-slate-400 truncate mt-0.5">{subtitle}</p>
          )}
        </div>
      </div>
      {action && <div className="shrink-0 flex items-center gap-2">{action}</div>}
    </div>
  );
}

type ButtonVariant = "primary" | "secondary" | "danger" | "ghost" | "emerald";

const buttonStyles: Record<ButtonVariant, string> = {
  primary:
    "bg-cyan-500/15 hover:bg-cyan-500/25 text-cyan-200 border border-cyan-500/40",
  emerald:
    "bg-emerald-500/15 hover:bg-emerald-500/25 text-emerald-200 border border-emerald-500/40",
  secondary:
    "bg-[#141b27] hover:bg-[#1a2333] text-slate-200 border border-[#243044]",
  danger:
    "bg-rose-500/15 hover:bg-rose-500/25 text-rose-200 border border-rose-500/40",
  ghost:
    "bg-transparent hover:bg-[#141b27] text-slate-300 border border-transparent",
};

export function Button({
  children,
  variant = "secondary",
  size = "sm",
  disabled = false,
  className = "",
  ...rest
}: React.ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: ButtonVariant;
  size?: "xs" | "sm" | "md";
}) {
  const sizeClass =
    size === "xs"
      ? "px-2 py-1 text-[11px]"
      : size === "md"
      ? "px-3.5 py-2 text-xs"
      : "px-2.5 py-1.5 text-xs";

  return (
    <button
      disabled={disabled}
      className={`inline-flex items-center justify-center gap-1.5 font-medium rounded transition-colors disabled:opacity-40 disabled:cursor-not-allowed ${sizeClass} ${buttonStyles[variant]} ${className}`}
      {...rest}
    >
      {children}
    </button>
  );
}

export function KpiCard({
  label,
  value,
  subvalue,
  icon,
  tone = "cyan",
  barPct,
}: {
  label: string;
  value: string;
  subvalue?: string;
  icon?: React.ReactNode;
  tone?: Tone;
  barPct?: number;
}) {
  const barColor =
    tone === "rose"
      ? "bg-rose-500"
      : tone === "amber"
      ? "bg-amber-500"
      : tone === "emerald"
      ? "bg-emerald-500"
      : "bg-cyan-400";

  return (
    <Panel className="p-4 flex flex-col justify-between gap-2.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11px] font-medium uppercase tracking-wider text-slate-400">
          {label}
        </span>
        {icon && <span className="text-slate-500">{icon}</span>}
      </div>
      <div>
        <div className="text-xl font-mono font-semibold text-slate-100 tabular-nums tracking-tight">
          {value}
        </div>
        {subvalue && (
          <div className="text-xs font-mono text-slate-400 tabular-nums mt-0.5 truncate">
            {subvalue}
          </div>
        )}
      </div>
      {typeof barPct === "number" && (
        <div className="w-full h-1.5 bg-[#080b10] rounded-full overflow-hidden border border-[#1b2432]">
          <div
            className={`h-full transition-all duration-300 ${barColor}`}
            style={{ width: `${Math.max(0, Math.min(100, barPct))}%` }}
          />
        </div>
      )}
    </Panel>
  );
}

export function CopyButton({
  value,
  label = "Copy",
  size = "xs",
}: {
  value: string;
  label?: string;
  size?: "xs" | "sm";
}) {
  const [copied, setCopied] = useState(false);
  const handleCopy = async () => {
    const ok = await copyToClipboard(value);
    if (ok) {
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    }
  };
  return (
    <Button variant="secondary" size={size} onClick={handleCopy} type="button">
      {copied ? (
        <>
          <Check className="w-3.5 h-3.5 text-emerald-400" />
          <span className="text-emerald-300">Copied</span>
        </>
      ) : (
        <>
          <Copy className="w-3.5 h-3.5 text-slate-400" />
          <span>{label}</span>
        </>
      )}
    </Button>
  );
}

export function CodeBlock({
  code,
  label,
}: {
  code: string;
  label?: string;
}) {
  return (
    <div className="bg-[#080b10] border border-[#1b2432] rounded overflow-hidden">
      <div className="flex items-center justify-between px-3 py-1.5 border-b border-[#1b2432] bg-[#0c1018]">
        <span className="text-[11px] font-mono text-slate-400">
          {label || "command"}
        </span>
        <CopyButton value={code} />
      </div>
      <pre className="p-3 text-xs font-mono text-cyan-200/95 overflow-x-auto leading-relaxed whitespace-pre-wrap break-all">
        {code}
      </pre>
    </div>
  );
}

export function Modal({
  open,
  onClose,
  title,
  subtitle,
  children,
  maxWidth = "max-w-2xl",
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  subtitle?: string;
  children: React.ReactNode;
  maxWidth?: string;
}) {
  if (!open) return null;
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 backdrop-blur-xs p-4">
      <div
        className={`w-full ${maxWidth} bg-[#0f141d] border border-[#243044] rounded-md shadow-2xl max-h-[90vh] flex flex-col`}
      >
        <div className="flex items-center justify-between px-5 py-3.5 border-b border-[#1b2432]">
          <div>
            <h3 className="text-sm font-semibold text-slate-100">{title}</h3>
            {subtitle && (
              <p className="text-xs text-slate-400 mt-0.5">{subtitle}</p>
            )}
          </div>
          <button
            onClick={onClose}
            className="p-1 text-slate-400 hover:text-slate-100 rounded hover:bg-[#182130]"
            aria-label="Close"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
        <div className="overflow-y-auto p-5">{children}</div>
      </div>
    </div>
  );
}

export function EmptyState({
  icon,
  title,
  description,
  action,
}: {
  icon?: React.ReactNode;
  title: string;
  description?: string;
  action?: React.ReactNode;
}) {
  return (
    <div className="py-10 px-6 text-center flex flex-col items-center gap-2">
      {icon && <div className="text-slate-600 mb-1">{icon}</div>}
      <p className="text-sm font-medium text-slate-300">{title}</p>
      {description && (
        <p className="text-xs text-slate-500 max-w-md">{description}</p>
      )}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

export interface ToastItem {
  id: string;
  tone: "info" | "success" | "warning" | "error";
  title: string;
  detail?: string;
}

export function ToastStack({
  toasts,
  onDismiss,
}: {
  toasts: ToastItem[];
  onDismiss: (id: string) => void;
}) {
  if (toasts.length === 0) return null;
  return (
    <div className="fixed bottom-4 right-4 z-50 flex flex-col gap-2 w-80 max-w-[calc(100vw-2rem)]">
      {toasts.map((t) => {
        const border =
          t.tone === "error"
            ? "border-rose-500/50"
            : t.tone === "warning"
            ? "border-amber-500/50"
            : t.tone === "success"
            ? "border-emerald-500/50"
            : "border-cyan-500/40";
        const Icon =
          t.tone === "error"
            ? XCircle
            : t.tone === "warning"
            ? AlertTriangle
            : t.tone === "success"
            ? CheckCircle2
            : Info;
        const iconColor =
          t.tone === "error"
            ? "text-rose-400"
            : t.tone === "warning"
            ? "text-amber-400"
            : t.tone === "success"
            ? "text-emerald-400"
            : "text-cyan-400";

        return (
          <div
            key={t.id}
            className={`bg-[#0f141d] border ${border} rounded-md p-3 shadow-xl flex items-start gap-2.5`}
          >
            <Icon className={`w-4 h-4 shrink-0 mt-0.5 ${iconColor}`} />
            <div className="min-w-0 flex-1">
              <div className="text-xs font-semibold text-slate-100">
                {t.title}
              </div>
              {t.detail && (
                <div className="text-[11px] text-slate-400 mt-0.5 break-words">
                  {t.detail}
                </div>
              )}
            </div>
            <button
              onClick={() => onDismiss(t.id)}
              className="text-slate-500 hover:text-slate-200"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
