import { useEffect, useRef, useState } from "react";
import { commands, on, EVENTS, type CalendarEvent, type Engine, type TrayAction } from "./ipc";
import { fmtClock } from "./useCalendar";

/** Keeps the macOS menu-bar item in sync with app state and routes its clicks
 *  back into the app. No-op outside Tauri (calls just reject quietly). */
export function useTray(opts: {
  recording: boolean;
  transcribing: boolean;
  elapsed: number;
  onToggleRecord: () => void;
  onSettings: () => void;
}) {
  const [next, setNext] = useState<CalendarEvent | null>(null);
  // Processing engine shown as Local ✓ / Cloud ✓. get_engine / set_engine are
  // the single source of truth; engine://changed keeps every view in sync
  // (Settings → Processing, onboarding, this menu). `bump` re-pushes the menu
  // state after a click, since macOS toggles a check item on its own.
  const [engine, setEngine] = useState<Engine>("local");
  const [bump, setBump] = useState(0);
  useEffect(() => {
    let alive = true;
    let un: (() => void) | undefined;
    commands
      .getEngine()
      .then((e) => alive && setEngine(e))
      .catch(() => {});
    on<Engine>(EVENTS.engineChanged, (e) => {
      setEngine(e.payload === "cloud" ? "cloud" : "local");
      setBump((b) => b + 1);
    })
      .then((u) => (alive ? (un = u) : u()))
      .catch(() => {});
    return () => {
      alive = false;
      un?.();
    };
  }, []);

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
        engine,
      })
      .catch(() => {});
  }, [opts.recording, opts.transcribing, opts.elapsed, engine, bump, next]);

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
      else if (a.action === "engine") {
        const want: Engine = a.value === "cloud" ? "cloud" : "local";
        // set_engine persists and broadcasts engine://changed (handled above).
        commands.setEngine(want).catch(() => setBump((b) => b + 1));
      }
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
