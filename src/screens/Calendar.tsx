import PageHeader from "../components/PageHeader";
import EmptyState from "../components/EmptyState";
import CalendarEventRow from "../components/CalendarEventRow";
import { useState } from "react";
import { Card, SectionHead, Btn, Banner } from "../components/ui";
import CalendarConnect from "../components/calendar/CalendarConnect";
import { CalendarHealthChip } from "../components/calendar/CalendarStatusChip";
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
  const [wizardOpen, setWizardOpen] = useState(false);
  const broken = cal.sources.filter((s) => s.state === "needs_reconnect" || s.state === "error");

  return (
    <div className="animate-fade">
      <PageHeader
        title="Calendar"
        sub="Next two weeks"
        right={
          cal.connected ? (
            <div className="flex items-center gap-2">
              <CalendarHealthChip health={cal.health} count={cal.sources.length} broken={broken.length} />
              <Btn sm variant="ghost" onClick={() => setWizardOpen(true)}>
                Add calendar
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

      {broken.length > 0 && (
        <Banner
          tone="warn"
          className="mb-5"
          action={
            <Btn sm variant="ghost" onClick={() => onNavigate("settings")}>
              Fix in Settings
            </Btn>
          }
        >
          {broken.map((s) => (
            <div key={s.id}>
              <span className="font-medium">{s.label}:</span> {s.message ?? "This calendar isn't syncing."}
            </div>
          ))}
          {cal.events.length > 0 && broken.length < cal.sources.length && (
            <div className="mt-1 text-muted">Meetings from your other calendars are still shown below.</div>
          )}
        </Banner>
      )}
      {cal.error && (
        <Banner tone="error" className="mb-5">
          {cal.error}
        </Banner>
      )}

      {wizardOpen && (
        <CalendarConnect onClose={() => setWizardOpen(false)} onConnected={cal.refresh} />
      )}

      {!cal.connected ? (
        <EmptyState
          icon={<CalendarIcon className="w-6 h-6" />}
          title="Connect your calendar"
          body="Glyph reads your upcoming meetings, spots Meet, Zoom and Teams links, and can ask to record when each one starts. It never changes your calendar."
          action={
            <Btn variant="primary" onClick={() => setWizardOpen(true)}>
              Connect your calendar
            </Btn>
          }
        />
      ) : cal.events.length === 0 ? (
        <EmptyState
          icon={<CalendarIcon className="w-6 h-6" />}
          title={cal.loading ? "Loading meetings…" : broken.length === cal.sources.length ? "Can't load meetings" : "No upcoming meetings"}
          body={broken.length === cal.sources.length ? "Your calendars need reconnecting before meetings can show here." : "Nothing scheduled in the next two weeks. New events will show up here automatically."}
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
