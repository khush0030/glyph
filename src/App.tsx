import { useCallback, useEffect, useRef, useState } from "react";
import Sidebar from "./components/Sidebar";
import Dashboard from "./screens/Dashboard";
import Calendar from "./screens/Calendar";
import Notes from "./screens/Notes";
import Meeting from "./screens/Meeting";
import Settings from "./screens/Settings";
import Onboarding from "./components/Onboarding";
import RecordingBar from "./components/RecordingBar";
import { commands, on, EVENTS, type NoteSource, type CalendarEvent, type PromptPayload } from "./lib/ipc";
import { useMeetingScheduler } from "./lib/useMeetingScheduler";
import { useRecordingController } from "./lib/useRecordingController";
import { useSettings } from "./lib/useSettings";
import { useTheme } from "./lib/useTheme";
import { useTray, setProcessingEngine } from "./lib/useTray";

export type Page = "dashboard" | "calendar" | "notes" | "meeting" | "settings";

export default function App() {
  const [page, setPage] = useState<Page>("dashboard");
  const [meetingNoteId, setMeetingNoteId] = useState<string | null>(null);

  // Load the persisted theme and apply `.dark` to <html> on startup.
  useTheme();

  // First-run permission walk-through, shown until completed/skipped once.
  const { values: settings, set: setSetting, loaded: settingsLoaded } = useSettings();
  const [onboardDismissed, setOnboardDismissed] = useState(false);
  const showOnboarding =
    settingsLoaded && settings.onboarded !== "yes" && !onboardDismissed;
  const finishOnboarding = useCallback(() => {
    setOnboardDismissed(true);
    setSetting("onboarded", "yes");
  }, [setSetting]);

  // App-level recording lifecycle — survives navigation; shown/stoppable anywhere.
  const rec = useRecordingController();

  const viewActiveRecording = useCallback(() => {
    if (rec.activeNoteId) {
      setMeetingNoteId(rec.activeNoteId);
      setPage("meeting");
    }
  }, [rec.activeNoteId]);

  // Create a fresh note row, open the Meeting view, and (if recording) start.
  const openMeeting = useCallback(
    async (recording: boolean, opts?: { title?: string; source?: NoteSource }) => {
      // Already recording? Don't start a second one — jump to the active meeting.
      if (recording && (rec.recording || rec.transcribing)) {
        viewActiveRecording();
        return;
      }
      try {
        const source = opts?.source ?? (recording ? "recorded" : "manual");
        const title = opts?.title ?? (recording ? "Untitled meeting" : "New note");
        const id = await commands.createNote(source, title);
        setMeetingNoteId(id);
        setPage("meeting");
        if (recording) await rec.start(id);
      } catch (e) {
        console.error("could not create note", e);
      }
    },
    [rec, viewActiveRecording]
  );

  // Fire at a meeting's start: auto-record, or ask via the floating prompt
  // window (same surface join-detection uses).
  const onAuto = useCallback(
    (ev: CalendarEvent) => openMeeting(true, { title: ev.title, source: "calendar" }),
    [openMeeting]
  );
  const onAsk = useCallback((ev: CalendarEvent) => {
    return commands
      .showPrompt({
        kind: "starting",
        title: ev.title,
        platform: ev.platform,
        startTs: ev.startTs,
        attendees: ev.attendees,
        eventId: ev.id,
      })
      .catch((e) => {
        console.error("show_prompt failed", e);
        return false;
      });
  }, []);
  useMeetingScheduler(onAuto, onAsk);

  // Record clicked in the prompt window → the normal calendar-record path.
  const openMeetingRef = useRef(openMeeting);
  openMeetingRef.current = openMeeting;
  useEffect(() => {
    // `alive` guards the StrictMode double-mount: cleanup can run before on()
    // resolves, which would otherwise leak the first listener and fire Record
    // twice (two notes, and a second rec.start that errors "already recording").
    let alive = true;
    let un: (() => void) | undefined;
    on<PromptPayload>(EVENTS.promptRecord, (e) => {
      openMeetingRef.current(true, { title: e.payload.title, source: "calendar" });
    }).then((u) => {
      if (!alive) {
        u();
        return;
      }
      un = u;
    });
    return () => {
      alive = false;
      un?.();
    };
  }, []);

  // Open an existing saved note.
  function openNote(id: string) {
    setMeetingNoteId(id);
    setPage("meeting");
  }

  // Menu-bar item: mirror state, route its clicks.
  useTray({
    recording: rec.recording,
    transcribing: rec.transcribing,
    elapsed: rec.elapsed,
    engine: settings.engine,
    onToggleRecord: () => {
      if (rec.recording) rec.stop();
      else if (!rec.transcribing) openMeeting(true);
    },
    onSettings: () => setPage("settings"),
    onEngine: (e) => setProcessingEngine(setSetting, e),
  });

  // Keyboard shortcuts: ⌘1–3 pages, ⌘, settings, ⌘N new note, ⇧⌘R start/stop.
  const shortcutRef = useRef<(e: KeyboardEvent) => void>(() => {});
  shortcutRef.current = (e: KeyboardEvent) => {
    if (!e.metaKey || showOnboarding) return;
    const k = e.key.toLowerCase();
    const go = (p: Page) => {
      e.preventDefault();
      setPage(p);
    };
    if (k === "1") go("dashboard");
    else if (k === "2") go("calendar");
    else if (k === "3") go("notes");
    else if (k === ",") go("settings");
    else if (k === "n" && !e.shiftKey) {
      e.preventDefault();
      openMeeting(false);
    } else if (k === "r" && e.shiftKey) {
      e.preventDefault();
      if (rec.recording) rec.stop();
      else if (!rec.transcribing) openMeeting(true);
    }
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => shortcutRef.current(e);
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, []);

  if (showOnboarding) return <Onboarding onDone={finishOnboarding} />;

  const viewingActive = page === "meeting" && meetingNoteId === rec.activeNoteId;

  return (
    <div className="grid grid-cols-[224px_1fr] h-screen">
      <Sidebar
        page={page}
        onNavigate={setPage}
        onRecord={() => openMeeting(true)}
        recordingActive={rec.recording || rec.transcribing}
        onReturnToRecording={viewActiveRecording}
      />
      <main className="relative overflow-y-auto h-screen bg-bg">
        {/* Overlay title bar: a draggable strip across the top of the pane. */}
        <div data-tauri-drag-region className="drag sticky top-0 z-20 h-[28px] -mb-[28px] bg-gradient-to-b from-bg via-bg/80 to-transparent" />
        {!viewingActive && <RecordingBar ctl={rec} onView={viewActiveRecording} />}
        <div className={`px-12 pt-[56px] pb-20 mx-auto ${page === "meeting" ? "max-w-[800px]" : "max-w-[880px]"}`}>
          {page === "dashboard" && (
            <Dashboard
              onNavigate={setPage}
              onOpenMeeting={openMeeting}
              onOpenNote={openNote}
            />
          )}
          {page === "calendar" && (
            <Calendar onNavigate={setPage} onOpenMeeting={openMeeting} />
          )}
          {page === "notes" && (
            <Notes onOpenMeeting={openMeeting} onOpenNote={openNote} />
          )}
          {page === "meeting" && meetingNoteId && (
            <Meeting
              key={meetingNoteId}
              noteId={meetingNoteId}
              isRecording={rec.activeNoteId === meetingNoteId && rec.recording}
              transcribing={rec.activeNoteId === meetingNoteId && rec.transcribing}
              elapsed={rec.elapsed}
              level={rec.level}
              statusMsg={rec.statusMsg}
              recError={rec.error}
              finishedToken={rec.finishedToken}
              onStop={rec.stop}
              onDeleted={() => setPage("notes")}
            />
          )}
          {page === "settings" && <Settings />}
        </div>
      </main>
    </div>
  );
}
