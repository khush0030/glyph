import { useEffect, useRef, useState } from "react";
import { commands, on, EVENTS, type CalendarEvent, type TrayAction } from "./ipc";
import { fmtClock } from "./useCalendar";

/** Processing engine switch used by the menu bar.
 *  TODO(feat/local-first): swap to the dedicated engine getter/setter IPC once
 *  that branch lands; for now it writes the existing `engine` setting. */
export function setProcessingEngine(
  set: (key: string, value: string) => void,
  engine: "private" | "cloud"
) {
  set("engine", engine);
}

/** Keeps the macOS menu-bar item in sync with app state and routes its clicks
 *  back into the app. No-op outside Tauri (calls just reject quietly). */
export function useTray(opts: {
  recording: boolean;
  transcribing: boolean;
  elapsed: number;
  engine: string;
  onToggleRecord: () => void;
  onSettings: () => void;
  onEngine: (engine: "private" | "cloud") => void;
}) {
  const [next, setNext] = useState<CalendarEvent | null>(null);

  // Next meeting: refresh every 5 minutes.
  useEffect(() => {
    let alive = true;
    const load = () =>
      commands
        .calendarUpcoming()
        .then((evs) => alive && setNext(evs.find((e) => e.endTs > Date.now()) ?? null))
        .catch(() => alive && setNext(null));
    load();
    const t = setInterval(load, 5 * 60_000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, []);

  useEffect(() => {
    const when = next ? fmtClock(next.startTs) : null;
    commands
      .trayUpdate({
        recording: opts.recording,
        transcribing: opts.transcribing,
        elapsedSec: opts.elapsed,
        nextTitle: next?.title ?? null,
        nextTime: when ? `${when.t} ${when.ampm}` : null,
        engine: opts.engine,
      })
      .catch(() => {});
  }, [opts.recording, opts.transcribing, opts.elapsed, opts.engine, next]);

  // Route menu clicks. Ref so the listener is registered once.
  const ref = useRef(opts);
  ref.current = opts;
  useEffect(() => {
    let alive = true;
    let un: (() => void) | undefined;
    on<TrayAction>(EVENTS.trayAction, (e) => {
      const a = e.payload;
      if (a.action === "toggle-record") ref.current.onToggleRecord();
      else if (a.action === "settings") ref.current.onSettings();
      else if (a.action === "engine" && (a.value === "private" || a.value === "cloud"))
        ref.current.onEngine(a.value);
    })
      .then((u) => {
        if (!alive) u();
        else un = u;
      })
      .catch(() => {});
    return () => {
      alive = false;
      un?.();
    };
  }, []);
}
