import { useState } from "react";
import AddActionItem from "./AddActionItem";
import { avatarFor } from "../lib/avatar";
import { isDevanagari } from "../lib/useTranscript";
import { CheckIcon } from "./Icons";

export interface DisplayActionItem {
  id?: string;
  text: string;
  assignee?: string;
  dueHint?: string;
}

function Row({ item, onDelete }: { item: DisplayActionItem; onDelete?: () => void }) {
  const av = item.assignee ? avatarFor(item.assignee) : null;
  // Done state is visual only for now (not persisted by the backend yet).
  const [done, setDone] = useState(false);
  return (
    <div className="group flex items-start gap-3 py-[7px] -mx-2 px-2 rounded-[8px] transition-colors hover:bg-ink/[0.025]">
      <button
        type="button"
        role="checkbox"
        aria-checked={done}
        aria-label={done ? "Mark as not done" : "Mark as done"}
        onClick={() => setDone((d) => !d)}
        className={`mt-[4px] w-[16px] h-[16px] rounded-[5px] border shrink-0 grid place-items-center transition-colors ${
          done ? "bg-ink border-ink text-bg" : "border-faint/70 hover:border-muted"
        }`}
      >
        {done && <CheckIcon className="w-[11px] h-[11px]" />}
      </button>
      <div
        className={`flex-1 font-serif text-[17px] leading-[1.55] ${done ? "text-faint line-through" : "text-ink"} ${
          isDevanagari(item.text) ? "dev text-[16px]" : ""
        }`}
      >
        {item.text}
      </div>
      <div className="flex items-center gap-2 shrink-0 mt-[2px]">
        {item.dueHint && <span className="text-micro text-muted bg-sunken rounded-full px-2 py-[2px]">{item.dueHint}</span>}
        {av && (
          <span className="inline-flex items-center gap-[6px] text-[13px] text-muted">
            <span
              className="w-[18px] h-[18px] rounded-full text-white grid place-items-center text-[10.5px] font-semibold"
              style={{ background: av.color }}
            >
              {av.initial}
            </span>
            {item.assignee}
          </span>
        )}
        {onDelete && (
          <button
            type="button"
            onClick={onDelete}
            className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 text-faint hover:text-rec text-[17px] leading-none w-5 h-5 transition-opacity"
            aria-label="Delete action item"
          >
            ×
          </button>
        )}
      </div>
    </div>
  );
}

export default function ActionItems({
  items,
  onAdd,
  onDelete,
}: {
  items: DisplayActionItem[];
  onAdd: (text: string) => void;
  onDelete?: (id: string) => void;
}) {
  return (
    <div>
      {items.map((it, i) => (
        <Row key={it.id ?? i} item={it} onDelete={it.id && onDelete ? () => onDelete(it.id!) : undefined} />
      ))}
      <AddActionItem onAdd={onAdd} />
    </div>
  );
}
