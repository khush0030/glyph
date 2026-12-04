import PageHeader from "../components/PageHeader";
import EmptyState from "../components/EmptyState";
import CalendarEventRow from "../components/CalendarEventRow";
import NoteRow from "../components/NoteRow";
import { Btn, Card, Kbd, SectionHead, Badge } from "../components/ui";
import { PlusIcon, CalendarIcon, NotesIcon, ChevronRightIcon } from "../components/Icons";
import { greeting, longDate } from "../lib/datetime";
import { useCalendar, fmtClock } from "../lib/useCalendar";
import { useNotesList } from "../lib/useNotesList";
import type { CalendarEvent } from "../lib/ipc";
import type { Page } from "../App";

function relStart(ts: number): string {
  const min = Math.round((ts - Date.now()) / 60000);
  if (min <= 0) return "Now";
  if (min < 60) return `In ${min} min`;
  const h = Math.round(min / 60);
  return h < 24 ? `In ${h} h` : new Date(ts).toLocaleDateString(undefined, { weekday: "long" });
}

// The next meeting, given room to breathe: the one thing on Home you act on.
function NextMeeting({ ev, onRecord }: { ev: CalendarEvent; onRecord: () => void }) {
  const { t, ampm } = fmtClock(ev.startTs);
  return (
    <Card className="px-6 py-5">
      <div className="flex items-center gap-6">
        <div className="flex-1 min-w-0">
          <div className="text-[13px] font-medium text-indigo mb-[6px]">{relStart(ev.startTs)}</div>
          <div className="font-serif text-[23px] leading-[1.25] text-ink truncate">{ev.title}</div>
          <div className="text-small text-muted mt-[6px] flex items-center gap-2">
            <span className="tabular-nums">
              {t} {ampm}
            </span>
            {ev.platform && <span className="text-faint">·</span>}
            {ev.platform && <Badge color="rgb(var(--c-green))">{ev.platform}</Badge>}
            {ev.attendees.length > 0 && <span className="text-faint">·</span>}
            {ev.attendees.length > 0 && <span className="truncate">{ev.attendees.slice(0, 3).join(", ")}</span>}
          </div>
        </div>
        <Btn variant="record" onClick={onRecord}>
          <span className="w-[7px] h-[7px] rounded-full bg-rec" /> Record
        </Btn>
      </div>
    </Card>
  );
}

export default function Dashboard({
  onNavigate,
  onOpenMeeting,
  onOpenNote,
}: {
  onNavigate: (p: Page) => void;
  onOpenMeeting: (recording: boolean) => void;
  onOpenNote: (id: string) => void;
}) {
  const cal = useCalendar();
  const [first, ...later] = cal.events.slice(0, 4);
  const { notes } = useNotesList();
  const recent = notes.slice(0, 5);

  const viewAll = (p: Page) => (
    <button
      type="button"
      onClick={() => onNavigate(p)}
      className="text-[13px] text-muted hover:text-ink inline-flex items-center gap-[2px]"
    >
      View all <ChevronRightIcon className="w-[12px] h-[12px]" />
    </button>
  );

  return (
    <div className="animate-fade">
      <PageHeader
        title={greeting()}
        sub={longDate()}
        right={
          <>
            <Btn variant="ghost" onClick={() => onOpenMeeting(false)} title="New note (⌘N)">
              <PlusIcon className="w-[14px] h-[14px]" /> New note
            </Btn>
            <Btn variant="primary" onClick={() => onOpenMeeting(true)} title="Start recording (⇧⌘R)">
              <span className="w-[7px] h-[7px] rounded-full bg-rec" /> Start recording
            </Btn>
          </>
        }
      />

      <SectionHead title="Up next" action={cal.connected && cal.events.length > 0 ? viewAll("calendar") : undefined} className="mt-0" />
      {cal.connected ? (
        first ? (
          <div className="space-y-3">
            <NextMeeting ev={first} onRecord={() => onOpenMeeting(true)} />
            {later.length > 0 && (
              <Card>
                {later.map((ev) => (
                  <CalendarEventRow key={ev.id} ev={ev} />
                ))}
              </Card>
            )}
          </div>
        ) : (
          <EmptyState title="A clear calendar" body="Nothing scheduled soon. New meetings appear here automatically." />
        )
      ) : (
        <EmptyState
          icon={<CalendarIcon className="w-6 h-6" />}
          title="See what’s coming up"
          body="Connect your calendar and Glyph can offer to record each meeting with a video link as it starts."
          action={<Btn onClick={() => onNavigate("calendar")}>Connect your calendar</Btn>}
        />
      )}

      <SectionHead title="Recent notes" action={notes.length > 5 ? viewAll("notes") : undefined} />
      {recent.length > 0 ? (
        <Card>
          {recent.map((n) => (
            <NoteRow key={n.id} note={n} onOpen={onOpenNote} />
          ))}
        </Card>
      ) : (
        <EmptyState
          icon={<NotesIcon className="w-6 h-6" />}
          title="Your notes will live here"
          body="Record a meeting or start a blank note. Glyph writes the summary and action items for you."
          action={
            <span className="inline-flex items-center gap-3">
              <Btn variant="primary" onClick={() => onOpenMeeting(true)}>
                <span className="w-[7px] h-[7px] rounded-full bg-rec" /> Start recording
              </Btn>
              <Kbd>⇧⌘R</Kbd>
            </span>
          }
        />
      )}
    </div>
  );
}
