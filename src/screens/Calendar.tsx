import PageHeader from "../components/PageHeader";
import EmptyState from "../components/EmptyState";
import CalendarEventRow from "../components/CalendarEventRow";
import { useState } from "react";
import { Card, SectionHead, Btn } from "../components/ui";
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
        sub="Upcoming meetings · auto-detected video links"
        right={
          cal.connected ? (
            <div className="flex items-center gap-2">
              <CalendarHealthChip health={cal.health} count={cal.sources.length} broken={broken.length} />
              <Btn sm onClick={() => setWizardOpen(true)}>
                Add calendar
              </Btn>
              <button
                type="button"
                onClick={() => onNavigate("settings")}
                className="text-[12px] text-faint hover:text-muted"
              >
                Manage
              </button>
            </div>
          ) : undefined
        }
      />

      {broken.length > 0 && (
        <div className="mb-4 px-4 py-3 rounded-r text-[12.5px] text-amber bg-amber-soft flex items-start justify-between gap-4">
          <div>
            {broken.map((s) => (
              <div key={s.id}>
                <b>{s.label}:</b> {s.message ?? "This calendar isn't syncing."}
              </div>
            ))}
            {cal.events.length > 0 && broken.length < cal.sources.length && (
              <div className="mt-1 text-muted">Meetings from your other calendars are still shown below.</div>
            )}
          </div>
          <button
            type="button"
            onClick={() => onNavigate("settings")}
            className="shrink-0 font-semibold underline"
          >
            Fix in Settings
          </button>
        </div>
      )}

      {wizardOpen && (
        <CalendarConnect onClose={() => setWizardOpen(false)} onConnected={cal.refresh} />
      )}

      {!cal.connected ? (
        <EmptyState
          icon={<CalendarIcon className="w-7 h-7" />}
          title="No calendar connected"
          body="Connect your calendar to list upcoming meetings, detect Meet/Zoom/Teams links, and get a record prompt when a call starts."
          action={
            <Btn variant="primary" onClick={() => setWizardOpen(true)}>
              Connect your calendar
            </Btn>
          }
        />
      ) : cal.events.length === 0 ? (
        <EmptyState
          icon={<CalendarIcon className="w-7 h-7" />}
          title={cal.loading ? "Loading meetings…" : broken.length === cal.sources.length ? "Can't load meetings" : "No upcoming meetings"}
          body="Nothing scheduled in the next two weeks. New events will show up here automatically."
        />
      ) : (
        groups.map((day) => (
          <div key={day.label}>
            <SectionHead title={day.label} />
            <Card className="mb-2">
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
