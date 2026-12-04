import { useCallback, useEffect, useState } from "react";
import PageHeader from "../components/PageHeader";
import EmptyState from "../components/EmptyState";
import NoteRow from "../components/NoteRow";
import { Card, SectionHead, Btn } from "../components/ui";
import { PlusIcon, NotesIcon, RecordDotIcon, ChevronDownIcon, TrashIcon } from "../components/Icons";
import { commands, type NoteSummary } from "../lib/ipc";
import { noteTime } from "../lib/useNotesList";
import { useNotesList, groupNotesByDay } from "../lib/useNotesList";

export default function Notes({
  onOpenMeeting,
  onOpenNote,
}: {
  onOpenMeeting: (recording: boolean) => void;
  onOpenNote: (id: string) => void;
}) {
  const { notes, loading, reload } = useNotesList();
  const groups = groupNotesByDay(notes);

  return (
    <div className="animate-fade">
      <PageHeader
        title="Notes"
        sub={notes.length > 0 ? `${notes.length} saved on this Mac` : "Your meeting notes, saved on this Mac"}
        right={
          <Btn variant="ghost" onClick={() => onOpenMeeting(false)} title="New note (⌘N)">
            <PlusIcon className="w-[15px] h-[15px]" /> New note
          </Btn>
        }
      />

      {!loading && notes.length === 0 ? (
        <EmptyState
          icon={<NotesIcon className="w-7 h-7" />}
          title="No notes yet"
          body="Record a meeting or start a blank note. Everything is stored on this Mac, never on our servers."
          action={
            <Btn variant="primary" onClick={() => onOpenMeeting(true)}>
              <RecordDotIcon className="w-[15px] h-[15px]" /> Start recording
            </Btn>
          }
        />
      ) : (
        groups.map((day) => (
          <div key={day.label}>
            <SectionHead title={day.label} />
            <Card>
              {day.items.map((n) => (
                <NoteRow key={n.id} note={n} onOpen={onOpenNote} />
              ))}
            </Card>
          </div>
        ))
      )}
      <RecentlyDeleted onRestored={reload} />
    </div>
  );
}

// Calm, collapsed-by-default list of soft-deleted notes with a Restore action.
// Hidden entirely when there is nothing to restore (or the backend lacks it).
function RecentlyDeleted({ onRestored }: { onRestored: () => void }) {
  const [items, setItems] = useState<NoteSummary[]>([]);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(() => {
    commands.listDeletedNotes().then(setItems).catch(() => setItems([]));
  }, []);
  useEffect(load, [load]);

  if (items.length === 0) return null;

  async function restore(id: string) {
    setBusy(id);
    try {
      await commands.restoreNote(id);
      load();
      onRestored();
    } catch (e) {
      console.error("restore failed", e);
    } finally {
      setBusy(null);
    }
  }

  return (
    <section className="mt-12">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        className="flex items-center gap-2 text-[12.5px] text-muted hover:text-ink"
      >
        <TrashIcon className="w-[14px] h-[14px]" />
        Recently deleted
        <span className="text-faint tabular-nums">{items.length}</span>
        <ChevronDownIcon className={`w-[13px] h-[13px] transition-transform ${open ? "" : "-rotate-90"}`} />
      </button>
      {open && (
        <div className="mt-3 rounded-r border border-line-soft divide-y divide-line-soft animate-fade">
          {items.map((n) => (
            <div key={n.id} className="flex items-center gap-4 px-5 h-[48px]">
              <span className="flex-1 min-w-0 truncate text-[13.5px] text-muted">{n.title || "Untitled"}</span>
              <span className="text-[12px] text-faint tabular-nums">{noteTime(n.updatedAt)}</span>
              <Btn sm variant="ghost" onClick={() => restore(n.id)} disabled={busy === n.id}>
                {busy === n.id ? "Restoring…" : "Restore"}
              </Btn>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
