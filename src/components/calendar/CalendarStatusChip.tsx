import type { CalendarSourceState } from "../../lib/ipc";
import type { CalendarHealth } from "../../lib/useCalendar";

// Small status chips for calendar sources. Plain structure on purpose: the
// visual style is expected to be restyled with the rest of the UI.

const TONE = {
  ok: "text-green bg-green-soft",
  warn: "text-amber bg-amber-soft",
  bad: "text-rec bg-rec-soft",
  idle: "text-muted bg-line-soft",
} as const;

function Chip({ tone, children }: { tone: keyof typeof TONE; children: React.ReactNode }) {
  return (
    <span
      className={`inline-flex items-center gap-[6px] text-[12px] font-semibold px-[10px] py-[4px] rounded-[20px] ${TONE[tone]}`}
    >
      <span className="w-[6px] h-[6px] rounded-full bg-current" />
      {children}
    </span>
  );
}

/** Status of one source. */
export function SourceStatusChip({ state }: { state: CalendarSourceState }) {
  switch (state) {
    case "ok":
      return <Chip tone="ok">Connected</Chip>;
    case "needs_reconnect":
      return <Chip tone="warn">Needs reconnect</Chip>;
    case "error":
      return <Chip tone="bad">Can't sync</Chip>;
    default:
      return <Chip tone="idle">Checking…</Chip>;
  }
}

/** One-glance summary for page headers. Never green when something's broken. */
export function CalendarHealthChip({
  health,
  count,
  broken,
}: {
  health: CalendarHealth;
  count: number;
  broken: number;
}) {
  if (health === "none") return <Chip tone="idle">No calendar connected</Chip>;
  if (health === "attention")
    return (
      <Chip tone={broken === count ? "bad" : "warn"}>
        {broken === count
          ? `Calendar${count === 1 ? "" : "s"} not syncing`
          : `${broken} of ${count} calendars need${broken === 1 ? "s" : ""} attention`}
      </Chip>
    );
  return (
    <Chip tone="ok">
      {count} calendar{count === 1 ? "" : "s"} connected
    </Chip>
  );
}
