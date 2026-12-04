import type { CalendarSourceState } from "../../lib/ipc";
import type { CalendarHealth } from "../../lib/useCalendar";
import { Pill } from "../ui";

// Small status chips for calendar sources, built on the shared Pill.
// "bad" (nothing syncing) uses the rec tone; "idle" is the neutral off tone.

const TONE = {
  ok: "ok",
  warn: "warn",
  bad: "rec",
  idle: "off",
} as const;

function Chip({ tone, children }: { tone: keyof typeof TONE; children: React.ReactNode }) {
  return <Pill tone={TONE[tone]}>{children}</Pill>;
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
