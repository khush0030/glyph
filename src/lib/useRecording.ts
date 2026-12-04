import { useCallback, useEffect, useRef, useState } from "react";
import { commands, on, EVENTS } from "./ipc";
import { friendlyError, logClientError } from "./errors";

/** idle → recording ⇄ reconnecting (sidecar restarting) → interrupted (sidecar
 *  could not come back; audio so far is kept, Stop saves it). */
export type RecordingPhase = "idle" | "recording" | "reconnecting" | "interrupted";

export interface RecordingState {
  recording: boolean;
  phase: RecordingPhase;
  /** Live RMS level 0..1 from the sidecar, for the indicator. */
  level: number;
  /** Seconds elapsed since start. */
  elapsed: number;
  /** Saved WAV path after stop. */
  wavPath: string | null;
  /** User-facing message (raw errors go to the log only). */
  error: string | null;
  start: () => Promise<void>;
  /** Stops and resolves with the saved WAV path (or null on error). */
  stop: () => Promise<string | null>;
}

/** Drives a real recording via the Tauri audio commands + events. Safe to call
 *  outside Tauri (e.g. plain vite): start() just records an error then. */
export function useRecording(): RecordingState {
  const [phase, setPhase] = useState<RecordingPhase>("idle");
  const [level, setLevel] = useState(0);
  const [elapsed, setElapsed] = useState(0);
  const [wavPath, setWavPath] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setInterval> | null>(null);
  const startedAt = useRef<number>(0);
  const phaseRef = useRef<RecordingPhase>("idle");
  phaseRef.current = phase;

  const stopTimer = useCallback(() => {
    if (timer.current) clearInterval(timer.current);
    timer.current = null;
  }, []);

  const startTimer = useCallback(
    (from: number) => {
      stopTimer();
      startedAt.current = from;
      setElapsed(Math.floor((Date.now() - from) / 1000));
      // Derive elapsed from the start timestamp, not an accumulator: WebKit
      // throttles setInterval when the window is backgrounded during a call.
      timer.current = setInterval(
        () => setElapsed(Math.floor((Date.now() - startedAt.current) / 1000)),
        1000
      );
    },
    [stopTimer]
  );

  // Level + lifecycle events for the hook's whole lifetime. `alive` guards the
  // StrictMode double-mount (cleanup before on() resolves would leak).
  useEffect(() => {
    let alive = true;
    const uns: Array<() => void> = [];
    const keep = (u: () => void) => (alive ? uns.push(u) : u());
    on<{ rms: number }>(EVENTS.recordingLevel, (e) => {
      if (phaseRef.current !== "idle") setLevel(e.payload.rms);
    })
      .then(keep)
      .catch(() => {});
    on<{ state?: string }>(EVENTS.recordingStatus, (e) => {
      if (phaseRef.current === "idle") return;
      const s = e.payload?.state;
      if (s === "reconnecting") {
        setLevel(0);
        setPhase("reconnecting");
      } else if (s === "recording") setPhase("recording");
      else if (s === "interrupted") {
        setLevel(0);
        setPhase("interrupted");
      }
    })
      .then(keep)
      .catch(() => {});

    // Resync after a webview reload: the backend may still be recording.
    commands
      .recordingActive()
      .then((path) => {
        if (alive && path && phaseRef.current === "idle") {
          setPhase("recording");
          startTimer(Date.now());
        }
      })
      .catch(() => {});

    return () => {
      alive = false;
      uns.forEach((u) => u());
      stopTimer();
    };
  }, [startTimer, stopTimer]);

  const start = useCallback(async () => {
    setError(null);
    setWavPath(null);
    try {
      await commands.startRecording("manual");
      setPhase("recording");
      startTimer(Date.now());
    } catch (e) {
      logClientError("start_recording", e);
      stopTimer();
      setPhase("idle");
      setError(friendlyError(e, "start"));
    }
  }, [startTimer, stopTimer]);

  const stop = useCallback(async (): Promise<string | null> => {
    let path: string | null = null;
    try {
      path = await commands.stopRecording();
      setWavPath(path);
    } catch (e) {
      logClientError("stop_recording", e);
      setError(friendlyError(e, "stop"));
    } finally {
      stopTimer();
      setPhase("idle");
      setLevel(0);
    }
    return path;
  }, [stopTimer]);

  return {
    recording: phase !== "idle",
    phase,
    level,
    elapsed,
    wavPath,
    error,
    start,
    stop,
  };
}
