import { Seg, Btn } from "./ui";
import { PlatformTile, AvatarStack, StatusPill, PingDot } from "./pop";
import { fmtClock } from "../lib/useCalendar";
import { dayLabel } from "../lib/datetime";
import type { CalendarEvent } from "../lib/ipc";

function soon(ts: number, end: number): { text: string; live: boolean } | null {
  const now = Date.now();
  if (now >= ts && now < end) return { text: "Live now", live: true };
  const m = Math.round((ts - now) / 60000);
  if (m >= 0 && m <= 60) return { text: m <= 1 ? "Starting" : `In ${m} min`, live: m <= 1 };
  return null;
}

// One meeting row from Google Calendar.
export default function CalendarEventRow({
  ev,
  showRecord = false,
  showDay = false,
  onRecord,
  autoRecord,
  onAutoRecordChange,
}: {
  ev: CalendarEvent;
  showRecord?: boolean;
  /** Show the day under the time (Home lists several days in one list). */
  showDay?: boolean;
  onRecord?: () => void;
  autoRecord?: "ask" | "auto";
  onAutoRecordChange?: (v: "ask" | "auto") => void;
}) {
  const { t, ampm } = fmtClock(ev.startTs);
  const status = soon(ev.startTs, ev.endTs);
  const durMin = Math.max(0, Math.round((ev.endTs - ev.startTs) / 60000));
  return (
    <div className="flex items-center gap-4 px-5 py-[13px] hover:bg-ink/[0.02] transition-colors">
      {ev.platform ? (
        <PlatformTile platform={ev.platform} size={34} />
      ) : (
        <PlatformTile size={34} color="rgb(var(--c-sunken))">
          <span className="text-faint text-[13px]">—</span>
        </PlatformTile>
      )}
      <div className={`${showDay ? "w-[84px]" : "w-[62px]"} shrink-0 tabular-nums`}>
        {showDay && (
          <div className="text-[12px] font-medium text-muted leading-tight mb-[2px] whitespace-nowrap">
            {dayLabel(ev.startTs)}
          </div>
        )}
        <span className="text-[15px] font-medium text-ink">{t}</span>
        <span className="text-[12px] text-faint ml-[3px]">{ampm}</span>
      </div>
      <div className="flex-1 min-w-0">
        <div className="flex items-center gap-2 min-w-0">
          <span className="text-[15px] font-medium text-ink truncate">{ev.title}</span>
          {status && <StatusPill live={status.live}>{status.text}</StatusPill>}
        </div>
        <div className="text-[13px] text-muted mt-[3px] flex items-center gap-2 min-w-0">
          <span>{ev.platform ?? "No video link"}</span>
          {durMin > 0 && <span className="text-faint">·</span>}
          {durMin > 0 && <span>{durMin} min</span>}
        </div>
      </div>
      <AvatarStack people={ev.attendees} max={3} size={24} />
      {ev.link && (
        <Seg
          options={["Ask", "Auto"]}
          title="Auto-record"
          value={autoRecord ? (autoRecord === "auto" ? 1 : 0) : undefined}
          initial={autoRecord === "auto" ? 1 : 0}
          onChange={onAutoRecordChange ? (i) => onAutoRecordChange(i === 1 ? "auto" : "ask") : undefined}
        />
      )}
      {showRecord && (
        <Btn sm onClick={onRecord}>
          <PingDot size={6} /> Record
        </Btn>
      )}
    </div>
  );
}
