import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { BrandMark } from "./components/Brand";
import { commands, on, EVENTS, type PromptPayload } from "./lib/ipc";
import { useTheme } from "./lib/useTheme";

const AUTO_HIDE_MS = 60_000;

type Platform = { color: string; glyph: string };
const PLATFORMS: Record<string, Platform> = {
  Zoom: { color: "#2D8CFF", glyph: "Z" },
  Teams: { color: "#5B5FC7", glyph: "T" },
  "Google Meet": { color: "#1E8E3E", glyph: "M" },
  "Web call": { color: "#2E8058", glyph: "◎" },
};
const AVATAR_TONES = ["#7C6BD6", "#D9822B", "#2E8058", "#C2556B", "#3B7BD4", "#8A6D3B"];

function initials(name: string) {
  const clean = name.split("@")[0].replace(/[._-]+/g, " ").trim();
  const parts = clean.split(/\s+/).filter(Boolean);
  return ((parts[0]?.[0] ?? "?") + (parts[1]?.[0] ?? "")).toUpperCase();
}
function tone(name: string) {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return AVATAR_TONES[h % AVATAR_TONES.length];
}
function displayName(name: string) {
  const local = name.split("@")[0].replace(/[._-]+/g, " ");
  return local.replace(/\b\w/g, (c) => c.toUpperCase());
}

/** Live status line: ticks every second so the card never feels frozen. */
function statusLine(p: PromptPayload, shownAt: number, now: number): { text: string; live: boolean } {
  if (p.kind === "detected" || !p.startTs) {
    const s = Math.max(0, Math.floor((now - shownAt) / 1000));
    return { text: `Live · ${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`, live: true };
  }
  const diff = Math.round((p.startTs - now) / 60_000);
  if (diff > 1) return { text: `Starts in ${diff} min`, live: false };
  if (diff === 1) return { text: "Starts in 1 min", live: false };
  if (diff >= -1) return { text: "Starting now", live: true };
  return { text: `Started ${-diff} min ago`, live: true };
}

/** Root of the always-on-top `prompt` window. Shows the card pushed by Rust
 *  (`meeting://detected`), hides on Dismiss / Record / call end / 60 s. */
export default function PromptWindow({ preview }: { preview?: PromptPayload } = {}) {
  useTheme();
  const [p, setP] = useState<PromptPayload | null>(preview ?? null);
  const [shownAt, setShownAt] = useState(() => Date.now());
  const [now, setNow] = useState(() => Date.now());
  const [left, setLeft] = useState(AUTO_HIDE_MS);
  const [hover, setHover] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const last = useRef(Date.now());

  useLayoutEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
  }, []);

  const show = useCallback((next: PromptPayload) => {
    setP(next);
    setShownAt(Date.now());
    setLeft(AUTO_HIDE_MS);
    setLeaving(false);
  }, []);

  useEffect(() => {
    if (preview) return;
    let alive = true;
    let gotEvent = false;
    const uns: Array<() => void> = [];
    commands
      .promptCurrent()
      .then((cur) => {
        if (alive && !gotEvent && cur) show(cur);
      })
      .catch(() => {});
    on<PromptPayload>(EVENTS.meetingDetected, (e) => {
      gotEvent = true;
      show(e.payload);
    }).then((u) => (alive ? uns.push(u) : u()));
    on<void>(EVENTS.meetingEnded, () => setP(null)).then((u) => (alive ? uns.push(u) : u()));
    return () => {
      alive = false;
      uns.forEach((u) => u());
    };
  }, [preview, show]);

  // Animate out, then run the action.
  const exit = useCallback((fn: () => void) => {
    setLeaving(true);
    setTimeout(() => {
      setP(null);
      fn();
    }, 160);
  }, []);

  const dismiss = useCallback(() => exit(() => commands.promptDismiss().catch(() => {})), [exit]);
  // Auto-hide is not a Dismiss: walking away shouldn't start the cooldown.
  const timeout = useCallback(() => exit(() => commands.promptTimeout().catch(() => {})), [exit]);
  const record = useCallback(() => {
    if (!p) return;
    const cur = p;
    exit(() =>
      commands.promptRecord(cur).catch((e) => {
        console.error("prompt_record failed", e);
        show(cur);
      }),
    );
  }, [p, exit, show]);

  // One clock drives the live status and the countdown; hover pauses the countdown.
  useEffect(() => {
    if (!p) return;
    last.current = Date.now();
    const t = setInterval(() => {
      const n = Date.now();
      const dt = n - last.current;
      last.current = n;
      setNow(n);
      if (!hover && !preview) setLeft((l) => l - dt);
    }, 250);
    return () => clearInterval(t);
  }, [p, hover, preview]);

  useEffect(() => {
    if (p && left <= 0 && !leaving) timeout();
  }, [p, left, leaving, timeout]);

  useEffect(() => {
    if (!p) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Enter") record();
      else if (e.key === "Escape") dismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [p, record, dismiss]);

  if (!p) return <div className="h-screen w-screen" />;

  const plat = (p.platform && PLATFORMS[p.platform]) || { color: "#7C6BD6", glyph: "◎" };
  const title = !p.title || p.title === "Meeting" ? (p.platform ? `${p.platform} call` : "Untitled call") : p.title;
  const status = statusLine(p, shownAt, now);
  const people = p.attendees.slice(0, 4);
  const extra = p.attendees.length - people.length;
  const pct = Math.max(0, Math.min(1, left / AUTO_HIDE_MS));

  return (
    <div className="h-screen w-screen p-2">
      <div
        onMouseEnter={() => setHover(true)}
        onMouseLeave={() => setHover(false)}
        className={`glyph-pop relative overflow-hidden h-full bg-surface border border-line rounded-[16px] flex flex-col ${
          leaving ? "glyph-pop-out" : "glyph-pop-in"
        }`}
      >
        {/* soft platform glow */}
        <div
          className="pointer-events-none absolute -top-16 -left-10 w-48 h-40 rounded-full opacity-[0.16] blur-2xl"
          style={{ background: plat.color }}
        />

        <div className="relative flex gap-3 px-4 pt-[14px]">
          <div
            className="shrink-0 w-[38px] h-[38px] rounded-[11px] grid place-items-center text-white font-semibold text-[16px] shadow-[inset_0_0_0_0.5px_rgba(255,255,255,.25)]"
            style={{ background: plat.color }}
          >
            {plat.glyph}
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <span
                className={`inline-flex items-center gap-[6px] text-[11.5px] font-medium px-[7px] py-[2px] rounded-full ${
                  status.live ? "bg-rec-soft text-rec" : "bg-indigo-soft text-indigo"
                }`}
              >
                <span className={`w-[6px] h-[6px] rounded-full ${status.live ? "bg-rec glyph-blink" : "bg-indigo"}`} />
                <span className="tabular-nums">{status.text}</span>
              </span>
              <span className="ml-auto flex items-center gap-[6px] text-[11.5px] text-faint">
                <BrandMark size={14} /> Glyph
              </span>
              <button
                type="button"
                onClick={dismiss}
                aria-label="Close"
                title="Close (esc)"
                className="-mr-1 w-[22px] h-[22px] grid place-items-center rounded-full text-faint hover:text-ink hover:bg-ink/[0.07] transition-colors"
              >
                <svg viewBox="0 0 12 12" className="w-[10px] h-[10px]" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round">
                  <path d="M2 2l8 8M10 2l-8 8" />
                </svg>
              </button>
            </div>
            <div className="font-serif text-[19px] leading-[1.25] text-ink truncate mt-[6px]">{title}</div>
          </div>
        </div>

        <div className="relative flex items-center gap-2 px-4 mt-[10px] min-h-[24px]">
          {people.length > 0 ? (
            <>
              <div className="flex -space-x-[4px]">
                {people.map((a) => (
                  <span
                    key={a}
                    title={a}
                    className="w-[26px] h-[26px] rounded-full grid place-items-center text-[9.5px] tracking-[-0.02em] font-semibold text-white ring-2 ring-surface"
                    style={{ background: tone(a) }}
                  >
                    {initials(a)}
                  </span>
                ))}
                {extra > 0 && (
                  <span className="w-[26px] h-[26px] rounded-full grid place-items-center text-[9.5px] tracking-[-0.02em] font-semibold bg-sunken text-muted ring-2 ring-surface">
                    +{extra}
                  </span>
                )}
              </div>
              <span className="text-[12.5px] text-muted truncate">
                {people.slice(0, 2).map(displayName).join(", ")}
                {p.attendees.length > 2 && ` and ${p.attendees.length - 2} more`}
              </span>
            </>
          ) : (
            <span className="text-[12.5px] text-muted">
              {p.kind === "detected" ? "We noticed a call on your Mac." : "From your calendar."}
            </span>
          )}
        </div>

        <div className="relative flex gap-2 px-4 mt-auto pb-[14px]">
          <button
            type="button"
            onClick={record}
            className="group flex-1 flex items-center justify-center gap-2 h-[36px] bg-ink text-bg text-[14px] font-medium rounded-[10px] hover:bg-ink/85 active:scale-[0.98] transition"
          >
            <span className="relative w-[8px] h-[8px]">
              <span className="absolute inset-0 rounded-full bg-rec glyph-ping" />
              <span className="absolute inset-0 rounded-full bg-rec" />
            </span>
            Record with notes
            <kbd className="ml-1 text-[10.5px] font-sans px-[5px] py-[1px] rounded-[5px] bg-bg/15 text-bg/70">↵</kbd>
          </button>
          <button
            type="button"
            onClick={dismiss}
            className="h-[36px] px-3 text-[14px] rounded-[10px] text-muted hover:text-ink hover:bg-ink/[0.05] transition-colors flex items-center gap-[6px]"
          >
            Not now
            <kbd className="text-[10.5px] font-sans px-[5px] py-[1px] rounded-[5px] bg-sunken text-faint">esc</kbd>
          </button>
        </div>

        {/* countdown, pauses on hover */}
        <div className="absolute left-0 bottom-0 right-0 h-[2px] bg-line-soft">
          <div
            className="h-full transition-[width] duration-200 ease-linear"
            style={{ width: `${pct * 100}%`, background: hover ? "rgb(var(--c-faint))" : plat.color }}
          />
        </div>
      </div>
    </div>
  );
}
