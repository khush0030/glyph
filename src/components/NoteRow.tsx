import { noteTime } from "../lib/useNotesList";
import type { NoteSummary } from "../lib/ipc";
import { ChevronRightIcon } from "./Icons";

const SOURCE: Record<string, { label: string; tile: string; glyph: string }> = {
  recorded: { label: "Recorded", tile: "bg-rec-soft text-rec", glyph: "●" },
  calendar: { label: "Calendar", tile: "bg-green-soft text-green", glyph: "◷" },
  manual: { label: "Note", tile: "bg-indigo-soft text-indigo", glyph: "✎" },
};

// One saved-note row in the Home "Recent" list and the Notes library.
export default function NoteRow({
  note,
  onOpen,
}: {
  note: NoteSummary;
  onOpen: (id: string) => void;
}) {
  const count = note.actionItemCount;
  const src = SOURCE[note.source] ?? SOURCE.manual;
  return (
    <button
      type="button"
      onClick={() => onOpen(note.id)}
      className="group w-full flex items-center gap-4 px-5 h-[56px] text-left transition-colors hover:bg-ink/[0.025] focus-visible:bg-ink/[0.03]"
    >
      <span
        className={`w-[30px] h-[30px] rounded-[9px] grid place-items-center text-[13px] shrink-0 ${src.tile}`}
        title={src.label}
      >
        {src.glyph}
      </span>
      <span className="flex-1 min-w-0 text-[15px] font-medium text-ink truncate">
        {note.title || "Untitled"}
      </span>
      {count > 0 && (
        <span className="text-micro font-medium text-amber bg-amber-soft rounded-full px-2 py-[2px] shrink-0">
          {count} to-do{count === 1 ? "" : "s"}
        </span>
      )}
      <span className="text-[13px] text-faint shrink-0 tabular-nums w-[92px] text-right">{noteTime(note.updatedAt)}</span>
      <ChevronRightIcon className="w-[14px] h-[14px] text-faint opacity-0 group-hover:opacity-100 transition-opacity -mr-1" />
    </button>
  );
}
