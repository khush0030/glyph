import PageHeader from "../components/PageHeader";
import EmptyState from "../components/EmptyState";
import CalendarEventRow from "../components/CalendarEventRow";
import { Card, SectionHead, Btn, ConnPill, Banner } from "../components/ui";
import { CalendarIcon } from "../components/Icons";
import { useCalendar, groupByDay } from "../lib/useCalendar";
import { useAutoRecord } from "../lib/useAutoRecord";
import type { Page } from "../App";

export default function Calendar({
  onNavigate,
  onOpenMeeting,
}: {
  onNavigate: (p: Page) => void;
  onOpenMeeting: (recording: boolean) => void;
}) {
  const cal = useCalendar();
  const auto = useAutoRecord();
  const groups = groupByDay(cal.events);

  return (
    <div className="animate-fade">
      <PageHeader
        title="Calendar"
        sub="Next two weeks"
        right={
          cal.connected ? (
            <div className="flex items-center gap-2">
              <ConnPill>
                {cal.accounts.length} Google account{cal.accounts.length === 1 ? "" : "s"}
              </ConnPill>
              <Btn sm variant="ghost" onClick={() => cal.connect()}>
                {cal.loading ? "Waiting…" : "Add account"}
              </Btn>
              <button
                type="button"
                onClick={() => onNavigate("settings")}
                className="text-[12px] text-muted hover:text-ink px-1"
              >
                Manage
              </button>
            </div>
          ) : undefined
        }
      />

      {cal.error && (
        <Banner tone="error" className="mb-5">
          {cal.error}
        </Banner>
      )}

      {!cal.connected ? (
        <EmptyState
          icon={<CalendarIcon className="w-7 h-7" />}
          title="Connect your calendar"
          body="Glyph reads your upcoming meetings, spots Meet, Zoom and Teams links, and can ask to record when each one starts. It never changes your calendar."
          action={
            <div className="flex flex-col items-center gap-2">
              <Btn variant="primary" onClick={cal.connect}>
                {cal.loading ? "Waiting for Google…" : "Connect Google Calendar"}
              </Btn>
              <button
                type="button"
                onClick={() => onNavigate("settings")}
                className="text-[12px] text-faint hover:text-muted"
              >
                Add the OAuth client ID in Settings first
              </button>
            </div>
          }
        />
      ) : cal.events.length === 0 ? (
        <EmptyState
          icon={<CalendarIcon className="w-7 h-7" />}
          title={cal.loading ? "Loading meetings…" : "No upcoming meetings"}
          body="Nothing scheduled in the next two weeks. New events will show up here automatically."
        />
      ) : (
        groups.map((day) => (
          <div key={day.label}>
            <SectionHead title={day.label} />
            <Card>
              {day.items.map((ev) => (
                <CalendarEventRow
                  key={ev.id}
                  ev={ev}
                  showRecord
                  onRecord={() => onOpenMeeting(true)}
                  autoRecord={auto.get(ev.id)}
                  onAutoRecordChange={(v) => auto.set(ev.id, v)}
                />
              ))}
            </Card>
          </div>
        ))
      )}
    </div>
  );
}
