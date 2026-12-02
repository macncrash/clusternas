import React, { useState } from "react";
import { Check, Copy, X, AlertTriangle, CheckCircle2, Info, XCircle } from "lucide-react";
import { copyToClipboard } from "../lib/format";

export type Tone = "neutral" | "cyan" | "emerald" | "amber" | "rose";

const badgeStyles: Record<Tone, string> = {
  neutral: "bg-well text-ink-2 border-line",
  cyan: "bg-signal-soft text-signal border-signal-border",
  emerald: "bg-ok-bg text-ok-fg border-ok-border",
  amber: "bg-warn-bg text-warn-fg border-warn-border",
  rose: "bg-crit-bg text-crit-fg border-crit-border",
};

const dotStyles: Record<Tone, string> = {
  neutral: "bg-ink-3",
  cyan: "bg-signal",
  emerald: "bg-ok-fg",
  amber: "bg-warn-fg",
  rose: "bg-crit-fg",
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
  return <div className={`cn-panel rounded ${className}`}>{children}</div>;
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
    <div className="flex items-center justify-between gap-3 px-4 py-3 border-b border-line">
      <div className="flex items-center gap-2.5 min-w-0">
        {icon && <span className="text-signal shrink-0">{icon}</span>}
        <div className="min-w-0">
          <h2 className="text-sm font-semibold text-ink-1 tracking-tight truncate">
            {title}
          </h2>
          {subtitle && (
            <p className="text-xs text-ink-3 truncate mt-0.5">{subtitle}</p>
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
    "bg-signal hover:brightness-110 text-white border border-signal shadow-sm",
  emerald:
    "bg-ok-bg hover:brightness-95 text-ok-fg border border-ok-border",
  secondary:
    "bg-well hover:bg-hover text-ink-1 border border-line-strong",
  danger:
    "bg-crit-bg hover:brightness-95 text-crit-fg border border-crit-border",
  ghost:
    "bg-transparent hover:bg-well text-ink-2 hover:text-ink-1 border border-transparent",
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
      className={`inline-flex items-center justify-center gap-1.5 font-medium rounded transition-all disabled:opacity-40 disabled:cursor-not-allowed ${sizeClass} ${buttonStyles[variant]} ${className}`}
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
      ? "bg-crit-fg"
      : tone === "amber"
      ? "bg-warn-fg"
      : tone === "emerald"
      ? "bg-ok-fg"
      : "bg-signal";

  return (
    <Panel className="p-4 flex flex-col justify-between gap-2.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11px] font-mono font-medium uppercase tracking-wider text-ink-3">
          {label}
        </span>
        {icon && <span className="text-ink-3">{icon}</span>}
      </div>
      <div>
        <div className="text-xl font-mono font-semibold text-ink-1 tabular-nums tracking-tight">
          {value}
        </div>
        {subvalue && (
          <div className="text-xs font-mono text-ink-2 tabular-nums mt-0.5 truncate">
            {subvalue}
          </div>
        )}
      </div>
      {typeof barPct === "number" && (
        <div className="w-full h-1.5 bg-well rounded-full overflow-hidden border border-line">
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
          <Check className="w-3.5 h-3.5 text-ok-fg" />
          <span className="text-ok-fg">Copied</span>
        </>
      ) : (
        <>
          <Copy className="w-3.5 h-3.5 text-ink-3" />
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
    <div className="bg-code border border-rail-border rounded overflow-hidden">
      <div className="flex items-center justify-between px-3 py-1.5 border-b border-rail-border bg-code-header">
        <span className="text-[11px] font-mono text-[#a3a8b0]">
          {label || "command"}
        </span>
        <CopyButton value={code} />
      </div>
      <pre className="p-3 text-xs font-mono text-[#e8e9e4] overflow-x-auto leading-relaxed whitespace-pre-wrap break-all">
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
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-[2px] p-4">
      <div
        className={`w-full ${maxWidth} bg-surface border border-line-strong rounded shadow-2xl max-h-[90vh] flex flex-col`}
      >
        <div className="flex items-center justify-between px-5 py-3.5 border-b border-line">
          <div>
            <h3 className="text-sm font-semibold text-ink-1">{title}</h3>
            {subtitle && (
              <p className="text-xs text-ink-3 mt-0.5">{subtitle}</p>
            )}
          </div>
          <button
            onClick={onClose}
            className="p-1 text-ink-3 hover:text-ink-1 rounded hover:bg-well"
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
      {icon && <div className="text-ink-3 mb-1">{icon}</div>}
      <p className="text-sm font-medium text-ink-1">{title}</p>
      {description && (
        <p className="text-xs text-ink-3 max-w-md">{description}</p>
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
            ? "border-crit-border"
            : t.tone === "warning"
            ? "border-warn-border"
            : t.tone === "success"
            ? "border-ok-border"
            : "border-signal-border";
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
            ? "text-crit-fg"
            : t.tone === "warning"
            ? "text-warn-fg"
            : t.tone === "success"
            ? "text-ok-fg"
            : "text-signal";

        return (
          <div
            key={t.id}
            className={`cn-panel border ${border} rounded p-3 shadow-lg flex items-start gap-2.5`}
          >
            <Icon className={`w-4 h-4 shrink-0 mt-0.5 ${iconColor}`} />
            <div className="min-w-0 flex-1">
              <div className="text-xs font-semibold text-ink-1">{t.title}</div>
              {t.detail && (
                <div className="text-[11px] text-ink-2 mt-0.5 break-words">
                  {t.detail}
                </div>
              )}
            </div>
            <button
              onClick={() => onDismiss(t.id)}
              className="text-ink-3 hover:text-ink-1"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
