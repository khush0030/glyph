import { useCallback, useEffect, useLayoutEffect, useState } from "react";
import { Badge } from "./components/ui";
import { BrandMark } from "./components/Brand";
import { commands, on, EVENTS, type PromptPayload } from "./lib/ipc";
import { fmtClock } from "./lib/useCalendar";
import { useTheme } from "./lib/useTheme";

const AUTO_HIDE_MS = 60_000;
const PLATFORM_COLORS: Record<string, string> = {
  Zoom: "#3B7BD4",
  Teams: "#5B5FC7",
  "Google Meet": "#2E8058",
  "Web call": "#2E8058",
};

/** Root of the always-on-top `prompt` window. Shows the card pushed by Rust
 *  (`meeting://detected`), hides on Dismiss / Record / call end / 60 s. */
export default function PromptWindow() {
  useTheme();
  const [p, setP] = useState<PromptPayload | null>(null);

  // Frameless + transparent window: only the card itself paints. useLayoutEffect
  // so the background is set before paint — no flash of the default background.
  useLayoutEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
  }, []);

  useEffect(() => {
    let alive = true;
    // Guards promptCurrent()'s resolution from clobbering a newer payload
    // already delivered by meeting://detected while the fetch was in flight.
    let gotEvent = false;
    const uns: Array<() => void> = [];

    commands
      .promptCurrent()
      .then((cur) => {
        if (!alive || gotEvent) return;
        if (cur) setP(cur);
      })
      .catch(() => {});

    on<PromptPayload>(EVENTS.meetingDetected, (e) => {
      gotEvent = true;
      setP(e.payload);
    }).then((u) => {
      if (!alive) {
        u();
        return;
      }
      uns.push(u);
    });
    on<void>(EVENTS.meetingEnded, () => setP(null)).then((u) => {
      if (!alive) {
        u();
        return;
      }
      uns.push(u);
    });

    return () => {
      alive = false;
      uns.forEach((u) => u());
    };
  }, []);

  const dismiss = useCallback(() => {
    setP(null);
    commands.promptDismiss().catch(() => {});
  }, []);

  const record = useCallback(() => {
    if (!p) return;
    const cur = p;
    setP(null);
    commands.promptRecord(cur).catch((e) => {
      console.error("prompt_record failed", e);
      setP(cur);
    });
  }, [p]);

  // Auto-hide is not a Dismiss: walking away from the desk shouldn't start the
  // 2-minute cooldown and suppress the next detection.
  const timeout = useCallback(() => {
    setP(null);
    commands.promptTimeout().catch(() => {});
  }, []);

  useEffect(() => {
    if (!p) return;
    const t = setTimeout(timeout, AUTO_HIDE_MS);
    return () => clearTimeout(t);
  }, [p, timeout]);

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

  const when = p.startTs ? fmtClock(p.startTs) : null;
  const extra = p.attendees.length - 2;

  return (
    <div className="h-screen w-screen p-2">
      <div className="h-full relative overflow-hidden bg-surface border border-line rounded-[14px] px-4 py-[13px] flex flex-col animate-fade">
        <div className="flex items-center gap-2">
          <BrandMark size={16} />
          <span className="text-micro font-medium text-muted">
            {p.kind === "detected" ? "You joined a call" : "Your meeting is starting"}
          </span>
          {when && (
            <span className="ml-auto text-micro text-faint tabular-nums">
              {when.t} {when.ampm}
            </span>
          )}
        </div>
        <div className="font-serif text-[19px] leading-[1.25] text-ink truncate mt-[9px]">{!p.title || p.title === "Meeting" ? (p.platform ? `${p.platform} call` : "Untitled call") : p.title}</div>
        <div className="text-[13px] text-muted truncate mt-[3px] mb-auto flex items-center gap-2">
          {p.platform && <Badge color={PLATFORM_COLORS[p.platform] ?? "#8A8275"}>{p.platform}</Badge>}
          {p.platform && p.attendees.length > 0 && <span className="text-faint">·</span>}
          {p.attendees.length > 0 && (
            <span className="truncate">
              {p.attendees.slice(0, 2).join(", ")}
              {extra > 0 && ` +${extra}`}
            </span>
          )}
        </div>
        <div className="flex gap-2 mt-3">
          <button
            type="button"
            onClick={record}
            className="flex-1 flex items-center justify-center gap-[7px] h-[32px] bg-ink text-bg text-[14px] font-medium rounded-[8px] hover:bg-ink/85 transition-colors"
          >
            <span className="w-[7px] h-[7px] rounded-full bg-rec" /> Record
          </button>
          <button
            type="button"
            onClick={dismiss}
            className="h-[32px] px-4 text-[14px] rounded-[8px] text-muted hover:text-ink hover:bg-ink/[0.05] transition-colors"
          >
            Not now
          </button>
        </div>
        <div className="mt-2 text-[11px] text-faint">Glyph only records if you click Record · Enter / Esc</div>
        <div className="absolute left-0 bottom-0 h-[2px] bg-indigo/40 animate-[shrink_60s_linear_forwards]" style={{ width: "100%" }} />
      </div>
    </div>
  );
}
