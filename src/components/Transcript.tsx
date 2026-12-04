import { isDevanagari, type Segment } from "../lib/useTranscript";
import { Empty } from "./ui";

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
}: {
  segments: Segment[];
  partial: string;
  recording: boolean;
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

  return (
    <div className="selectable space-y-[14px]">
      {segments.map((seg, i) => (
        <div key={i} className="grid grid-cols-[48px_1fr] gap-4">
          <div className="text-[12.5px] text-faint pt-[4px] tabular-nums">{fmtTime(seg.startMs)}</div>
          <p
            className={`text-prose ${
              isDevanagari(seg.text) ? "dev text-[15.5px] leading-[1.75]" : "font-serif text-[17px] leading-[1.6]"
            }`}
          >
            {seg.text}
          </p>
        </div>
      ))}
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
