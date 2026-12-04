import { Seg, Badge, Btn } from "./ui";
import { fmtClock } from "../lib/useCalendar";
import type { CalendarEvent } from "../lib/ipc";

const platformColor = (p: string | null): string => {
  if (!p) return "rgb(var(--c-faint))";
  if (p.includes("Meet")) return "#2E8058";
  if (p.includes("Zoom")) return "#3B7BD4";
  if (p.includes("Teams")) return "#5B5FC7";
  return "rgb(var(--c-faint))";
};

// One meeting row from Google Calendar.
export default function CalendarEventRow({
  ev,
  showRecord = false,
  onRecord,
  autoRecord,
  onAutoRecordChange,
}: {
  ev: CalendarEvent;
  showRecord?: boolean;
  onRecord?: () => void;
  autoRecord?: "ask" | "auto";
  onAutoRecordChange?: (v: "ask" | "auto") => void;
}) {
  const { t, ampm } = fmtClock(ev.startTs);
  const durMin = Math.max(0, Math.round((ev.endTs - ev.startTs) / 60000));
  return (
    <div className="flex items-center gap-5 px-5 py-[14px]">
      <div className="w-[62px] shrink-0 tabular-nums">
        <span className="text-[15px] font-medium text-ink">{t}</span>
        <span className="text-[12px] text-faint ml-[3px]">{ampm}</span>
      </div>
      <div className="flex-1 min-w-0">
        <div className="text-[15px] font-medium text-ink truncate">{ev.title}</div>
        <div className="text-[13px] text-muted mt-[3px] flex items-center gap-2 min-w-0">
          <Badge color={platformColor(ev.platform)}>{ev.platform ?? "No video link"}</Badge>
          {durMin > 0 && <span className="text-faint">·</span>}
          {durMin > 0 && <span>{durMin} min</span>}
          {ev.attendees.length > 0 && <span className="text-faint">·</span>}
          {ev.attendees.length > 0 && <span className="truncate">{ev.attendees.slice(0, 3).join(", ")}</span>}
        </div>
      </div>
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
          <span className="w-[6px] h-[6px] rounded-full bg-rec" /> Record
        </Btn>
      )}
    </div>
  );
}
