// Glyph UI primitives ("Quiet paper" design system). Small, dependency-free,
// Tailwind-only. New components should build from these instead of hand-rolled
// class strings so the look stays consistent. Tokens live in src/index.css and
// tailwind.config.ts.
import { useEffect, useState, type ReactNode } from "react";

/* ---------------------------------------------------------------- surfaces */

/** Bordered paper card. Rows inside should use `divide-y divide-line-soft`. */
export function Card({
  children,
  className = "",
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={`bg-surface border border-line rounded-r shadow-card overflow-hidden divide-y divide-line-soft ${className}`}>
      {children}
    </div>
  );
}

/** Small uppercase heading above a group, with an optional right-side action. */
export function SectionHead({
  title,
  action,
  className = "",
}: {
  title: string;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div className={`flex items-baseline justify-between mt-8 mb-3 ${className}`}>
      <h2 className="eyebrow">{title}</h2>
      {action}
    </div>
  );
}

/** Settings-style row: title + plain-words description left, control right. */
export function Row({
  title,
  desc,
  control,
  icon,
  children,
}: {
  title: ReactNode;
  desc?: ReactNode;
  control?: ReactNode;
  icon?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="px-5 py-4">
      <div className="flex items-center justify-between gap-6">
        <div className="flex items-start gap-3 min-w-0">
          {icon && <div className="text-muted mt-[2px] shrink-0">{icon}</div>}
          <div className="min-w-0">
            <div className="text-[14.5px] font-medium text-ink">{title}</div>
            {desc && <div className="text-small text-muted mt-[3px] max-w-[470px]">{desc}</div>}
          </div>
        </div>
        {control && <div className="shrink-0">{control}</div>}
      </div>
      {children}
    </div>
  );
}

/** Centered overlay sheet. Closes on Escape and backdrop click. */
export function Modal({
  title,
  onClose,
  children,
  footer,
  width = 560,
  closeOnBackdrop = true,
}: {
  title: ReactNode;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  width?: number;
  /** False for forms whose half-typed input a stray click would lose. */
  closeOnBackdrop?: boolean;
}) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);
  return (
    <div
      onMouseDown={(e) => closeOnBackdrop && e.target === e.currentTarget && onClose()}
      className="fixed inset-0 z-50 flex items-center justify-center p-6 bg-[rgb(30_24_16/0.28)] dark:bg-[rgb(0_0_0/0.5)] backdrop-blur-[3px] animate-fade"
    >
      <div
        role="dialog"
        aria-modal="true"
        style={{ width }}
        className="max-w-full max-h-[86vh] flex flex-col bg-surface border border-line rounded-rl shadow-pop overflow-hidden"
      >
        <div className="flex items-center justify-between pl-6 pr-4 pt-5 pb-3">
          <h2 className="font-serif text-heading text-ink">{title}</h2>
          <IconButton label="Close" onClick={onClose}>
            <svg viewBox="0 0 24 24" className="ic w-4 h-4">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
          </IconButton>
        </div>
        <div className="px-6 pb-5 overflow-auto">{children}</div>
        {footer && (
          <div className="flex items-center justify-between gap-3 px-6 py-4 border-t border-line-soft bg-bg/60">
            {footer}
          </div>
        )}
      </div>
    </div>
  );
}

/** Inline notice. tone: info (neutral), warn, error, success. */
export function Banner({
  tone = "info",
  children,
  action,
  className = "",
}: {
  tone?: "info" | "warn" | "error" | "success";
  children: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  const t = {
    info: "bg-sunken text-prose border-line",
    warn: "bg-amber-soft text-amber border-amber/20",
    error: "bg-rec-soft text-rec border-rec/20",
    success: "bg-green-soft text-green border-green/20",
  }[tone];
  return (
    <div className={`flex items-center gap-3 px-4 py-3 rounded-r border text-small ${t} ${className}`} role={tone === "error" ? "alert" : undefined}>
      <div className="flex-1 min-w-0">{children}</div>
      {action}
    </div>
  );
}

/** Calm empty / zero-data state. */
export function Empty({
  icon,
  title,
  body,
  action,
}: {
  icon?: ReactNode;
  title: string;
  body?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="relative overflow-hidden bg-surface border border-line rounded-r px-8 py-10 flex flex-col items-center text-center">
      <div className="pointer-events-none absolute -top-20 left-1/2 -translate-x-1/2 w-72 h-44 rounded-full bg-indigo opacity-[0.07] blur-2xl" />
      {icon && (
        <div className="relative w-[44px] h-[44px] rounded-[13px] grid place-items-center bg-indigo-soft text-indigo mb-4">
          {icon}
        </div>
      )}
      <div className="font-serif text-[19px] text-ink">{title}</div>
      {body && <div className="text-small text-muted mt-[6px] max-w-[360px]">{body}</div>}
      {action && <div className="mt-5">{action}</div>}
    </div>
  );
}

/** Shimmering placeholder lines while something loads. */
export function Skeleton({ lines = [92, 86, 95, 64] }: { lines?: number[] }) {
  return (
    <div className="space-y-3" aria-busy="true" aria-label="Loading">
      {lines.map((w, i) => (
        <div key={i} className="skeleton h-[11px] rounded-full" style={{ width: `${w}%` }} />
      ))}
    </div>
  );
}

export function Spinner({ className = "w-4 h-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`animate-spin ${className}`} aria-hidden>
      <circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" strokeOpacity=".2" strokeWidth="2.5" />
      <path d="M21 12a9 9 0 0 0-9-9" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" />
    </svg>
  );
}

/* --------------------------------------------------------------- labelling */

export function Tag({ type }: { type: "Client" | "Internal" }) {
  const cls = type === "Client" ? "bg-indigo-soft text-indigo-deep" : "bg-sunken text-muted";
  return <span className={`text-micro font-medium px-2 py-[2px] rounded-full ${cls}`}>{type}</span>;
}

/** Coloured dot + label (platforms, sources). */
export function Badge({ color, children }: { color: string; children: ReactNode }) {
  return (
    <span className="text-[13px] text-muted inline-flex items-center gap-[6px]">
      <span className="w-[6px] h-[6px] rounded-full shrink-0" style={{ background: color }} />
      {children}
    </span>
  );
}

/** Small status pill: ok (green), warn, off (neutral), accent. */
export function Pill({
  tone = "off",
  children,
  dot = true,
}: {
  tone?: "ok" | "warn" | "off" | "accent" | "rec";
  children: ReactNode;
  dot?: boolean;
}) {
  const t = {
    ok: ["bg-green-soft text-green", "bg-green"],
    warn: ["bg-amber-soft text-amber", "bg-amber"],
    off: ["bg-sunken text-muted", "bg-faint"],
    accent: ["bg-indigo-soft text-indigo-deep", "bg-indigo"],
    rec: ["bg-rec-soft text-rec", "bg-rec"],
  }[tone];
  return (
    <span className={`inline-flex items-center gap-[6px] text-micro font-medium px-[9px] py-[3px] rounded-full ${t[0]}`}>
      {dot && <span className={`w-[5px] h-[5px] rounded-full ${t[1]}`} />}
      {children}
    </span>
  );
}

/** Connected pill used on Calendar header & Settings. */
export function ConnPill({ children }: { children: ReactNode }) {
  return <Pill tone="ok">{children}</Pill>;
}

/** Keyboard shortcut hint, e.g. <Kbd>⌘N</Kbd>. */
export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="font-sans text-[11.5px] text-faint border border-line rounded-[5px] px-[5px] py-[1px] leading-none">
      {children}
    </kbd>
  );
}

/* ---------------------------------------------------------------- controls */

/** Segmented control. Uncontrolled by default; pass `value`+`onChange` to
 *  control it (e.g. persisted settings). */
export function Seg({
  options,
  initial = 0,
  title,
  value,
  onChange,
}: {
  options: ReactNode[];
  initial?: number;
  title?: string;
  value?: number;
  onChange?: (index: number) => void;
}) {
  const [internal, setInternal] = useState(initial);
  const on = value ?? internal;
  const select = (i: number) => {
    if (value === undefined) setInternal(i);
    onChange?.(i);
  };
  return (
    <span title={title} role="radiogroup" aria-label={title} className="inline-flex bg-sunken border border-line-soft rounded-[8px] p-[2px]">
      {options.map((label, i) => (
        <button
          key={i}
          type="button"
          role="radio"
          aria-checked={on === i}
          onClick={() => select(i)}
          className={`text-[13px] px-[10px] py-[4px] rounded-[6px] transition-colors duration-150 ${
            on === i
              ? "bg-surface text-ink font-medium shadow-[0_1px_2px_rgba(40,30,20,.08),0_0_0_0.5px_rgba(40,30,20,.06)]"
              : "bg-transparent text-muted hover:text-ink"
          }`}
        >
          {label}
        </button>
      ))}
    </span>
  );
}

/** On/off switch (macOS style). */
export function Switch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={() => onChange(!checked)}
      className={`relative w-[34px] h-[20px] rounded-full transition-colors duration-200 ${
        checked ? "bg-indigo" : "bg-line"
      }`}
    >
      <span
        className={`absolute top-[2px] left-[2px] w-[16px] h-[16px] rounded-full bg-white shadow-[0_1px_2px_rgba(0,0,0,.25)] transition-transform duration-200 ${
          checked ? "translate-x-[14px]" : ""
        }`}
      />
    </button>
  );
}

type BtnVariant = "default" | "primary" | "lime" | "ghost" | "quiet" | "danger" | "record";
export function Btn({
  children,
  variant = "default",
  sm = false,
  onClick,
  disabled,
  type = "button",
  title,
  className = "",
  ...aria
}: {
  children: ReactNode;
  variant?: BtnVariant;
  sm?: boolean;
  onClick?: () => void;
  disabled?: boolean;
  type?: "button" | "submit";
  title?: string;
  className?: string;
  "aria-label"?: string;
}) {
  const base =
    "inline-flex items-center justify-center gap-[7px] whitespace-nowrap font-medium transition-[background-color,border-color,color,box-shadow,transform] duration-150 active:translate-y-[0.5px] disabled:opacity-45 disabled:pointer-events-none";
  const size = sm ? "text-[13.5px] h-[28px] px-[10px] rounded-[7px]" : "text-[14px] h-[32px] px-[13px] rounded-rs";
  const variants: Record<BtnVariant, string> = {
    default: "border border-line bg-surface text-ink shadow-card hover:border-faint/60",
    primary: "border border-transparent bg-ink text-bg hover:bg-ink/85",
    // `lime` kept for API compatibility; renders as the accent button.
    lime: "border border-transparent bg-indigo text-white hover:bg-indigo-deep dark:text-bg",
    ghost: "border border-transparent bg-transparent text-muted hover:text-ink hover:bg-ink/[0.05]",
    quiet: "border border-transparent bg-sunken text-ink hover:bg-line-soft",
    danger: "border border-transparent bg-rec text-white hover:bg-rec/90",
    record: "border border-rec/25 bg-rec-soft text-rec hover:border-rec/50",
  };
  return (
    <button
      type={type}
      onClick={onClick}
      disabled={disabled}
      title={title}
      aria-label={aria["aria-label"]}
      className={`${base} ${size} ${variants[variant]} ${className}`}
    >
      {children}
    </button>
  );
}

/** Square icon-only button. Always pass a label for screen readers. */
export function IconButton({
  label,
  onClick,
  children,
  className = "",
}: {
  label: string;
  onClick?: () => void;
  children: ReactNode;
  className?: string;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      title={label}
      aria-label={label}
      className={`grid place-items-center w-[28px] h-[28px] rounded-[7px] text-muted hover:text-ink hover:bg-ink/[0.06] transition-colors ${className}`}
    >
      {children}
    </button>
  );
}

/** Labelled form field wrapper. */
export function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <label className="block mb-4">
      <span className="block text-[13px] font-medium text-muted mb-[6px]">{label}</span>
      {children}
      {hint && <span className="block text-micro text-faint mt-[6px]">{hint}</span>}
    </label>
  );
}

/* ---------------------------------------------------------------- recording */

/** The always-visible red recording dot (consent indicator). */
export function RecDot({ size = 8 }: { size?: number }) {
  return <span className="rec-dot shrink-0" style={{ width: size, height: size }} aria-hidden />;
}

/** Live audio level meter: a row of bars driven by RMS 0..1. */
export function LevelMeter({ level, bars = 18, className = "" }: { level: number; bars?: number; className?: string }) {
  // Perceptual curve so quiet speech still moves the meter.
  const v = Math.min(1, Math.sqrt(Math.max(0, level)) * 1.15);
  return (
    <div className={`flex items-center gap-[2.5px] h-[18px] ${className}`} aria-hidden>
      {Array.from({ length: bars }, (_, i) => {
        // Bell-shaped envelope so the middle bars move most.
        const env = 0.35 + 0.65 * Math.sin((Math.PI * (i + 0.5)) / bars);
        const h = Math.max(0.14, Math.min(1, v * env * (0.75 + ((i * 37) % 10) / 30)));
        return (
          <span
            key={i}
            className="w-[2.5px] rounded-full bg-rec/80 transition-[height] duration-100 ease-out"
            style={{ height: `${h * 100}%` }}
          />
        );
      })}
    </div>
  );
}
