import { isDevanagari, type Segment } from "../lib/useTranscript";
import { useState } from "react";
import { Empty } from "./ui";

const LABEL = /^(You|Them|Speaker \d+):\s+/;

/** "Them: hi" → ["Them", "hi"]; no label → [null, text]. */
function splitLabel(text: string): [string | null, string] {
  const m = text.match(LABEL);
  return m ? [m[1], text.slice(m[0].length)] : [null, text];
}

// One speaker chip: shows the name (or label) and turns into an input to
// name / rename. Empty input puts the label back.
function SpeakerChip({
  label,
  name,
  onRename,
}: {
  label: string;
  name?: string;
  onRename?: (label: string, name: string) => Promise<void>;
}) {
  const [editing, setEditing] = useState(false);
  const [val, setVal] = useState(name ?? "");
  const [busy, setBusy] = useState(false);
  const save = async () => {
    if (!onRename) return;
    setBusy(true);
    try {
      await onRename(label, val.trim());
      setEditing(false);
    } finally {
      setBusy(false);
    }
  };
  if (editing) {
    return (
      <span className="inline-flex items-center gap-1 h-[28px] pl-2 pr-1 rounded-full border border-line bg-surface">
        <span className="text-[12px] text-faint">{label} =</span>
        <input
          autoFocus
          value={val}
          disabled={busy}
          placeholder="Name"
          onChange={(e) => setVal(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") save();
            if (e.key === "Escape") setEditing(false);
          }}
          onBlur={() => !busy && setEditing(false)}
          className="w-[120px] bg-transparent text-[13px] text-ink outline-none"
        />
      </span>
    );
  }
  return (
    <button
      type="button"
      disabled={!onRename}
      onClick={() => {
        setVal(name ?? "");
        setEditing(true);
      }}
      title={onRename ? `Name ${label}` : undefined}
      className="inline-flex items-center gap-[6px] h-[28px] px-3 rounded-full border border-line text-[13px] hover:bg-ink/[0.04] transition-colors disabled:cursor-default"
    >
      <span className="text-ink font-medium">{name ?? label}</span>
      {name && <span className="text-faint text-[12px]">{label}</span>}
      {onRename && <span className="text-faint text-[12px]">✎</span>}
    </button>
  );
}

function fmtTime(ms: number): string {
  const total = Math.floor(ms / 1000);
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${s.toString().padStart(2, "0")}`;
}

// Transcript: committed segments plus the in-progress partial. Devanagari lines
// keep their script via the .dev font — never translated.
export default function Transcript({
  segments,
  partial,
  recording,
  names = {},
  onRename,
}: {
  segments: Segment[];
  partial: string;
  recording: boolean;
  /** Speaker label → real name. */
  names?: Record<string, string>;
  onRename?: (label: string, name: string) => Promise<void>;
}) {
  if (segments.length === 0 && !partial) {
    return (
      <Empty
        title={recording ? "Listening…" : "No transcript yet"}
        body={
          recording
            ? "The transcript is written when you stop recording."
            : "Record this meeting and the full transcript will appear here."
        }
      />
    );
  }

  const labels = Array.from(
    new Set(segments.map((s) => splitLabel(s.text)[0]).filter((l): l is string => !!l && l !== "You"))
  );

  return (
    <div className="selectable space-y-[14px]">
      {labels.length > 0 && (
        <div className="flex flex-wrap items-center gap-2 pb-2 mb-1 border-b border-line">
          <span className="text-[12.5px] text-faint mr-1">Speakers</span>
          <SpeakerChip label="You" name="You" />
          {labels.map((l) => (
            <SpeakerChip key={l} label={l} name={names[l]} onRename={onRename} />
          ))}
        </div>
      )}
      {segments.map((seg, i) => {
        const [label, body] = splitLabel(seg.text);
        return (
          <div key={i} className="grid grid-cols-[48px_1fr] gap-4">
            <div className="text-[12.5px] text-faint pt-[4px] tabular-nums">{fmtTime(seg.startMs)}</div>
            <div>
              {label && (
                <div className={`text-[12.5px] font-medium mb-[2px] ${label === "You" ? "text-muted" : "text-ink"}`}>
                  {names[label] ?? label}
                </div>
              )}
              <p
                className={`text-prose ${
                  isDevanagari(body) ? "dev text-[15.5px] leading-[1.75]" : "font-serif text-[17px] leading-[1.6]"
                }`}
              >
                {body}
              </p>
            </div>
          </div>
        );
      })}
      {partial && (
        <div className="grid grid-cols-[48px_1fr] gap-4">
          <div className="text-[12.5px] text-faint pt-[4px]">·</div>
          <p className={`text-faint ${isDevanagari(partial) ? "dev text-[15.5px] leading-[1.75]" : "font-serif text-[17px] leading-[1.6]"}`}>
            {partial}
          </p>
        </div>
      )}
    </div>
  );
}
