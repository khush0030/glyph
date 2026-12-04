import { useCallback, useEffect, useRef, useState } from "react";
import { useRecording, type RecordingPhase } from "./useRecording";
import { useSettings } from "./useSettings";
import { commands, on, EVENTS, type AnalysisModelId, type NotesDepth } from "./ipc";
import { friendlyError, logClientError } from "./errors";

/** App-level recording controller. Owns the full lifecycle (start, the live
 *  session, and stop → transcribe → save → notes) so it survives page
 *  navigation. Any screen can show the active recording and stop it. */
export interface RecordingController {
  recording: boolean;
  /** recording / reconnecting (audio helper restarting) / interrupted / idle. */
  phase: RecordingPhase;
  elapsed: number;
  /** Live input level 0..1 (RMS) for the level meter; optional for mocks. */
  level?: number;
  /** User-facing error text; never a raw backend message. */
  error: string | null;
  /** Non-error heads-up, e.g. "recording stopped unexpectedly, audio saved". */
  notice: string | null;
  transcribing: boolean;
  statusMsg: string;
  /** The note currently being recorded (or transcribed), if any. */
  activeNoteId: string | null;
  /** Bumps each time a recording finishes, so the open note can reload. */
  finishedToken: number;
  start: (noteId: string) => Promise<void>;
  stop: () => Promise<void>;
  dismissNotice: () => void;
}

export function useRecordingController(): RecordingController {
  const rec = useRecording();
  const { values: settings } = useSettings();
  const [activeNoteId, setActiveNoteId] = useState<string | null>(null);
  const [transcribing, setTranscribing] = useState(false);
  const [statusMsg, setStatusMsg] = useState("");
  const [finishedToken, setFinishedToken] = useState(0);
  const [stopError, setStopError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const stopping = useRef(false);
  // Refs so the interrupted auto-stop and late callbacks never see stale values.
  const activeRef = useRef<string | null>(null);
  activeRef.current = activeNoteId;
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const recRef = useRef(rec);
  recRef.current = rec;

  // Backend transcription status (model download %, transcribing).
  useEffect(() => {
    let alive = true;
    let un: (() => void) | undefined;
    on<{ state: string; pct?: number }>(EVENTS.recordingStatus, (e) => {
      const p = e.payload;
      if (p.state === "downloading_model")
        setStatusMsg(`Downloading speech model… ${p.pct ?? 0}%`);
      else if (p.state === "uploading") setStatusMsg("Uploading audio…");
      else if (p.state === "transcribing")
        setStatusMsg(p.pct ? `Transcribing… ${p.pct}%` : "Transcribing…");
      else if (p.state === "recording" || p.state === "reconnecting" || p.state === "stopped")
        return; // recording lifecycle, not transcription progress
      else if (p.state) setStatusMsg("");
    })
      .then((u) => (alive ? (un = u) : u()))
      .catch(() => {});
    return () => {
      alive = false;
      un?.();
    };
  }, []);

  const start = useCallback(async (noteId: string) => {
    setStopError(null);
    setNotice(null);
    setActiveNoteId(noteId);
    await recRef.current.start();
  }, []);

  const stop = useCallback(async () => {
    if (stopping.current) return; // double click, or user Stop racing auto-stop
    stopping.current = true;
    const id = activeRef.current;
    const s = settingsRef.current;
    const duration = recRef.current.elapsed;
    setTranscribing(true);
    try {
      const wav = await recRef.current.stop();
      // No note (e.g. the window reloaded mid-recording): the backend is
      // stopped and the WAV is on disk; nothing to attach it to.
      if (!id) return;
      // Attach the audio to the note FIRST, so a transcription/LLM failure
      // never leaves the recording orphaned from its note.
      if (wav) await commands.setRecordingResult(id, wav, duration);
      // Read the engine fresh: it may have been switched from Settings or the
      // menu bar since this hook loaded its settings snapshot.
      const fresh = { ...s, ...(await commands.getSettings().catch(() => ({}))) };
      const engine = await commands.getEngine().catch(() => "local");
      const fallback = fresh.cloud_fallback === "on";
      let segs: Awaited<ReturnType<typeof commands.transcribeRecording>> = [];
      if (wav) {
        try {
          const lang = fresh.stt_language && fresh.stt_language !== "auto" ? fresh.stt_language : undefined;
          segs = await commands.transcribeRecording(wav, lang, engine, fallback);
        } catch (e) {
          logClientError("transcribe_recording", e);
          setStopError(friendlyError(e, "transcribe"));
          return;
        }
      }
      await commands.saveSegments(id, segs);
      // Fold into notes from the freshly-saved transcript + scratch.
      const note = await commands.getNote(id);
      const text = note.segments.map((x) => x.text).join("\n");
      if (text.trim() || note.scratch.trim()) {
        try {
          const g = await commands.generateNotes(
            text,
            note.scratch,
            fresh.analysis_model as AnalysisModelId,
            fresh.notes_depth as NotesDepth,
            engine,
            fallback,
            id
          );
          await commands.saveGenerated(id, g);
        } catch (e) {
          logClientError("generate_notes", e);
          setStopError("Transcript saved, but notes couldn't be generated. Try again from the note.");
        }
      }
      // After notes: generation reads Meet speaker names stored beside the audio.
      if (segs.length > 0 && s.audio_retention === "delete") {
        await commands.deleteAudio(id).catch((e) => logClientError("delete_audio", e));
      }
    } catch (e) {
      logClientError("stop_flow", e);
      setStopError(friendlyError(e, "stop"));
    } finally {
      stopping.current = false;
      setTranscribing(false);
      setStatusMsg("");
      setActiveNoteId(null);
      setFinishedToken((t) => t + 1);
    }
  }, []);

  // The audio helper died and couldn't be restarted: save what we have.
  useEffect(() => {
    if (rec.phase !== "interrupted") return;
    setNotice("Recording stopped unexpectedly. The audio captured up to that point was saved.");
    void stop();
  }, [rec.phase, stop]);

  return {
    recording: rec.recording,
    phase: rec.phase,
    elapsed: rec.elapsed,
    level: rec.level,
    error: stopError ?? rec.error,
    notice,
    transcribing,
    statusMsg,
    activeNoteId,
    finishedToken,
    start,
    stop,
    dismissNotice: () => setNotice(null),
  };
}
