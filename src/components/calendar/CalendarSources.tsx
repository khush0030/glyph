import type { CalendarSourceInfo } from "../../lib/ipc";
import { commands } from "../../lib/ipc";
import { SourceStatusChip } from "./CalendarStatusChip";

// List of connected calendars with per-source status and the one action that
// fixes each problem. Owns no data: the parent passes `useCalendar()` state.

const KIND_LABEL: Record<CalendarSourceInfo["kind"], string> = {
  apple: "Mac Calendar",
  ics: "Calendar link",
  google: "Google account",
};

function ago(ms: number | null): string {
  if (!ms) return "";
  const m = Math.round((Date.now() - ms) / 60000);
  if (m < 1) return "synced just now";
  if (m < 60) return `synced ${m} min ago`;
  return `synced ${Math.round(m / 60)} h ago`;
}

const linkBtn =
  "text-[12.5px] font-semibold border border-line rounded-[9px] px-[11px] py-[6px] hover:border-faint disabled:opacity-40";

export default function CalendarSources({
  sources,
  busy,
  onReconnectGoogle,
  onReplaceLink,
  onRemove,
  onAdd,
  onRetry,
}: {
  sources: CalendarSourceInfo[];
  busy?: boolean;
  onReconnectGoogle: () => void;
  /** Open the wizard to paste a fresh address for this ICS source. */
  onReplaceLink: (id: string) => void;
  onRemove: (id: string) => void;
  onAdd: () => void;
  onRetry: () => void;
}) {
  return (
    <div className="flex flex-col">
      {sources.length === 0 && (
        <div className="px-5 py-4 text-[13px] text-muted">
          No calendar connected yet. Connect one so Glyph can show your meetings and offer to record them.
        </div>
      )}
      {sources.map((s) => {
        const broken = s.state === "needs_reconnect" || s.state === "error";
        return (
          <div
            key={s.id}
            className="flex items-start justify-between gap-4 px-5 py-[14px] border-b border-line-soft"
          >
            <div className="min-w-0">
              <div className="flex items-center gap-2 flex-wrap">
                <span className="text-[14px] font-semibold truncate">{s.label}</span>
                <SourceStatusChip state={s.state} />
              </div>
              <div className="text-[12px] text-faint mt-[2px]">
                {KIND_LABEL[s.kind]}
                {s.state === "ok" && s.lastSyncMs ? ` · ${ago(s.lastSyncMs)}` : ""}
                {s.state === "ok" && s.eventCount != null
                  ? ` · ${s.eventCount} meeting${s.eventCount === 1 ? "" : "s"} in the next 2 weeks`
                  : ""}
              </div>
              {broken && s.message && (
                <div className="text-[12.5px] text-muted mt-[6px] max-w-[460px] leading-[1.45]">
                  {s.message}
                </div>
              )}
            </div>
            <div className="flex items-center gap-2 shrink-0">
              {broken && s.kind === "google" && (
                <button type="button" className={linkBtn} disabled={busy} onClick={onReconnectGoogle}>
                  {busy ? "Waiting for Google…" : "Reconnect"}
                </button>
              )}
              {broken && s.kind === "ics" && s.state === "needs_reconnect" && (
                <button type="button" className={linkBtn} onClick={() => onReplaceLink(s.id)}>
                  Paste new link
                </button>
              )}
              {broken && s.kind === "apple" && (
                <button type="button" className={linkBtn} onClick={() => commands.calendarOpenPrivacy()}>
                  Open System Settings
                </button>
              )}
              {s.state === "error" && (
                <button type="button" className={linkBtn} disabled={busy} onClick={onRetry}>
                  Try again
                </button>
              )}
              <button
                type="button"
                onClick={() => onRemove(s.id)}
                className="text-[12px] text-faint hover:text-muted px-1"
                aria-label={`Remove ${s.label}`}
              >
                Remove
              </button>
            </div>
          </div>
        );
      })}
      <div className="px-5 py-[14px]">
        <button type="button" className={linkBtn} onClick={onAdd}>
          {sources.length ? "Add another calendar" : "Connect a calendar"}
        </button>
      </div>
    </div>
  );
}
