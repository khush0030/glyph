import type { RecordingController } from "../lib/useRecordingController";
import { LevelMeter, RecDot, Spinner } from "./ui";
import { StopIcon } from "./Icons";

function fmt(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${s.toString().padStart(2, "0")}`;
}

/** App-wide recording strip — visible on every page while a recording is
 *  active or transcribing, so capture is always visible (consent) and can
 *  always be stopped. Hidden on the meeting being recorded, which shows its
 *  own larger live panel. */
export default function RecordingBar({
  ctl,
  onView,
}: {
  ctl: RecordingController;
  onView: () => void;
}) {
  if (!ctl.recording && !ctl.transcribing) {
    if (!ctl.notice) return null;
    // Plain heads-up (e.g. the audio helper died and the audio was saved).
    return (
      <div className="sticky top-0 z-30 flex justify-center pointer-events-none">
        <div
          role="status"
          className="pointer-events-auto mt-2 flex items-center gap-3 pl-4 pr-[6px] h-[36px] rounded-full bg-surface/95 backdrop-blur border border-line shadow-pop text-[13.5px] text-ink animate-fade"
        >
          <span>{ctl.notice}</span>
          <button
            type="button"
            onClick={ctl.dismissNotice}
            className="h-[26px] px-3 rounded-full text-muted hover:text-ink hover:bg-sunken"
          >
            OK
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="sticky top-0 z-30 flex justify-center pointer-events-none">
      <div
        role="status"
        className="pointer-events-auto mt-2 flex items-center gap-3 pl-3 pr-[6px] h-[36px] rounded-full bg-surface/95 backdrop-blur border border-line shadow-pop text-[13.5px] animate-fade"
      >
        {ctl.recording ? (
          <>
            <RecDot />
            <span className="font-medium text-ink tabular-nums">
              {ctl.phase === "reconnecting" ? "Reconnecting audio…" : "Recording"} {fmt(ctl.elapsed)}
            </span>
            <LevelMeter level={ctl.level ?? 0} bars={10} className="h-[14px]" />
            <button type="button" onClick={onView} className="text-muted hover:text-ink px-2">
              View
            </button>
            <button
              type="button"
              onClick={ctl.stop}
              className="inline-flex items-center gap-[5px] h-[26px] px-3 rounded-full bg-rec text-white font-medium hover:bg-rec/90"
            >
              <StopIcon className="w-[12px] h-[12px]" /> Stop
            </button>
          </>
        ) : (
          <>
            <Spinner className="w-[14px] h-[14px] text-indigo" />
            <span className="text-ink">{ctl.statusMsg || "Transcribing…"}</span>
            <button type="button" onClick={onView} className="text-muted hover:text-ink px-3">
              View
            </button>
          </>
        )}
      </div>
    </div>
  );
}
