import { useCallback, useEffect, useRef, useState } from "react";
import { Seg } from "../components/ui";
import RecordButton from "../components/RecordButton";
import NotesView from "../components/NotesView";
import Transcript from "../components/Transcript";
import EmailModal from "../components/EmailModal";
import { type Segment } from "../lib/useTranscript";
import { useSettings } from "../lib/useSettings";
import { buildNotePdfBase64 } from "../lib/pdf";
import { commands, type NoteDetail, type AnalysisModelId, type NotesDepth } from "../lib/ipc";

type Tab = "notes" | "transcript";

function fmt(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${s.toString().padStart(2, "0")}`;
}

// Recording is owned by the app-level controller (so it survives navigation and
// can be stopped from anywhere). This screen renders the note and, when it is
// the active recording, the live controls driven by props.
export default function Meeting({
  noteId,
  isRecording,
  transcribing,
  elapsed,
  statusMsg,
  recError,
  finishedToken,
  onStop,
  onDeleted,
}: {
  noteId: string;
  isRecording: boolean;
  transcribing: boolean;
  elapsed: number;
  statusMsg: string;
  recError: string | null;
  finishedToken: number;
  onStop: () => void;
  onDeleted: () => void;
}) {
  const [tab, setTab] = useState<Tab>(isRecording ? "transcript" : "notes");
  const [emailOpen, setEmailOpen] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [note, setNote] = useState<NoteDetail | null>(null);
  const [title, setTitle] = useState("");
  const [scratch, setScratch] = useState("");
  const [generating, setGenerating] = useState(false);
  const [genError, setGenError] = useState<string | null>(null);
  const [confirmingDelete, setConfirmingDelete] = useState(false);

  const { values: settings, set: setSetting } = useSettings();
  const disclosureOn = settings.auto_disclosure === "on";
  const depth = (settings.notes_depth as NotesDepth) ?? "concise";

  const reload = useCallback(async () => {
    const n = await commands.getNote(noteId);
    setNote(n);
    return n;
  }, [noteId]);

  // Load the note, and reload when this note's recording finishes (new
  // transcript + notes land) so the screen reflects them without navigation.
  useEffect(() => {
    (async () => {
      const n = await reload();
      setTitle(n.title);
      setScratch(n.scratch);
    })();
  }, [reload, finishedToken]);

  // After a recording finishes, show the notes tab.
  const prevFinished = useRef(finishedToken);
  useEffect(() => {
    if (finishedToken !== prevFinished.current) {
      prevFinished.current = finishedToken;
      setTab("notes");
    }
  }, [finishedToken]);

  // Debounced autosave of title + scratch.
  const titleTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const scratchTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  function onTitle(v: string) {
    setTitle(v);
    if (titleTimer.current) clearTimeout(titleTimer.current);
    titleTimer.current = setTimeout(() => commands.updateTitle(noteId, v).catch(() => {}), 500);
  }
  function onScratch(v: string) {
    setScratch(v);
    if (scratchTimer.current) clearTimeout(scratchTimer.current);
    scratchTimer.current = setTimeout(() => commands.saveScratch(noteId, v).catch(() => {}), 500);
  }

  const displaySegments: Segment[] = (note?.segments ?? []).map((s) => ({ ...s, isFinal: true }));
  const transcriptText = displaySegments.map((s) => s.text).join("\n");
  const canGenerate = transcriptText.trim().length > 0 || scratch.trim().length > 0;

  const generate = useCallback(
    async (depthOverride?: NotesDepth) => {
      setGenerating(true);
      setGenError(null);
      try {
        const model = settings.analysis_model as AnalysisModelId;
        const useDepth = depthOverride ?? (settings.notes_depth as NotesDepth);
        const engine = await commands.getEngine().catch(() => "local");
        const g = await commands.generateNotes(
          transcriptText,
          scratch,
          model,
          useDepth,
          engine,
          settings.cloud_fallback === "on"
        );
        await commands.saveGenerated(noteId, g);
        await reload();
        setTab("notes");
      } catch (e) {
        setGenError(String(e));
      } finally {
        setGenerating(false);
      }
    },
    [transcriptText, scratch, noteId, reload, settings.analysis_model, settings.notes_depth]
  );

  // Switch concise/detailed; persist it and re-run if notes already exist.
  const onSetDepth = useCallback(
    (d: NotesDepth) => {
      setSetting("notes_depth", d);
      if (note?.generated) generate(d);
    },
    [setSetting, note?.generated, generate]
  );

  async function addActionItem(text: string) {
    await commands.addActionItem(noteId, text).catch(() => {});
    reload();
  }
  async function deleteActionItem(id: string) {
    await commands.deleteActionItem(id).catch(() => {});
    reload();
  }
  async function remove() {
    await commands.deleteNote(noteId).catch(() => {});
    onDeleted();
  }

  // Build the PDF in the webview, hand the bytes to Rust to save + open.
  async function exportPdf() {
    if (!note) return;
    setExporting(true);
    setGenError(null);
    try {
      const b64 = buildNotePdfBase64(note);
      await commands.saveNotePdf(noteId, b64);
    } catch (e) {
      setGenError(`PDF export failed: ${e}`);
    } finally {
      setExporting(false);
    }
  }

  // Re-run transcription on the saved audio (e.g. after a bad first pass, or to
  // force a language), then regenerate notes. Only possible if audio was kept.
  const [retx, setRetx] = useState(false);
  async function retranscribe() {
    if (!note?.audioPath || retx) return;
    setRetx(true);
    setGenError(null);
    try {
      const lang =
        settings.stt_language && settings.stt_language !== "auto" ? settings.stt_language : undefined;
      const engine = await commands.getEngine().catch(() => "local");
      const fallback = settings.cloud_fallback === "on";
      const segs = await commands.transcribeRecording(note.audioPath, lang, engine, fallback);
      await commands.saveSegments(noteId, segs);
      const text = segs.map((s) => s.text).join("\n");
      if (text.trim() || scratch.trim()) {
        const g = await commands.generateNotes(
          text,
          scratch,
          settings.analysis_model as AnalysisModelId,
          depth,
          engine,
          fallback
        );
        await commands.saveGenerated(noteId, g);
      }
      await reload();
    } catch (e) {
      setGenError(`Re-transcription failed: ${e}`);
    } finally {
      setRetx(false);
    }
  }

  const isBusy = isRecording || transcribing || generating || retx;

  return (
    <div className="animate-fade">
      <div className="flex items-start justify-between gap-5 mb-[22px]">
        <div className="flex-1">
          <input
            value={title}
            onChange={(e) => onTitle(e.target.value)}
            spellCheck={false}
            aria-label="Meeting title"
            className="text-[24px] font-extrabold tracking-[-0.7px] border-none bg-transparent text-ink w-full outline-none"
          />
          <div className="text-[13px] text-faint mt-[5px]">
            {isRecording ? (
              <>
                <span className="text-rec font-semibold">● Recording {fmt(elapsed)}</span>{" "}
                · mic + system audio
              </>
            ) : transcribing || retx ? (
              <span className="text-indigo font-semibold">
                {statusMsg || "Transcribing on this Mac…"}
              </span>
            ) : recError ? (
              <span className="text-rec">Couldn’t start recording: {recError}</span>
            ) : note?.audioPath ? (
              <>Saved · audio on this Mac</>
            ) : (
              "Saved on this Mac"
            )}
          </div>
        </div>
        <div className="flex items-center gap-[9px] shrink-0">
          <Seg
            title="Transcription language"
            options={["Auto", <span className="dev">हिं</span>, "EN"]}
            value={["auto", "hi", "en"].indexOf(settings.stt_language) === -1 ? 0 : ["auto", "hi", "en"].indexOf(settings.stt_language)}
            onChange={(i) => setSetting("stt_language", ["auto", "hi", "en"][i])}
          />
          {isRecording ? (
            <RecordButton onStop={onStop} />
          ) : transcribing ? (
            <span className="text-[12.5px] font-semibold text-faint px-2 py-2">Transcribing…</span>
          ) : confirmingDelete ? (
            <span className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => setConfirmingDelete(false)}
                className="text-[12.5px] font-semibold text-faint hover:text-ink px-2 py-2"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={remove}
                className="text-[12.5px] font-semibold text-white bg-rec rounded-[9px] px-3 py-2"
              >
                Delete meeting?
              </button>
            </span>
          ) : (
            <button
              type="button"
              onClick={() => setConfirmingDelete(true)}
              disabled={isBusy}
              className="text-[12.5px] font-semibold text-faint hover:text-rec px-2 py-2 disabled:opacity-40"
            >
              Delete
            </button>
          )}
        </div>
      </div>

      {isRecording && disclosureOn && (
        <div className="flex items-center gap-[9px] mb-[18px] px-[14px] py-[10px] rounded-[11px] bg-rec-soft border border-rec/30 text-[12.5px] text-rec font-semibold">
          <span className="w-2 h-2 rounded-full bg-rec animate-pulse-dot shrink-0" />
          This call is being recorded &amp; transcribed.
        </div>
      )}

      <div className="flex gap-[26px] border-b border-line mb-[22px]">
        {(["notes", "transcript"] as Tab[]).map((t) => (
          <button
            key={t}
            type="button"
            onClick={() => setTab(t)}
            className={`text-[14px] font-semibold pb-3 px-[2px] cursor-pointer border-b-2 transition-[0.14s] flex items-center gap-[7px] bg-transparent ${
              tab === t ? "text-ink border-indigo" : "text-faint border-transparent"
            }`}
          >
            {t === "notes" ? "Notes" : "Transcript"}
            {t === "notes" && note?.generated && (
              <span className="text-[10px] bg-indigo-soft text-indigo-deep rounded-[20px] px-[7px] py-[1px] font-bold">AI</span>
            )}
            {t === "transcript" && displaySegments.length > 0 && (
              <span className="text-[10px] bg-line-soft text-muted rounded-[20px] px-[7px] py-[1px] font-bold">
                {displaySegments.length}
              </span>
            )}
          </button>
        ))}
      </div>

      {tab === "notes" ? (
        <div className="max-w-[820px]">
          <NotesView
            generated={note?.generated ?? null}
            actionItems={note?.actionItems ?? []}
            generating={generating}
            error={genError}
            canGenerate={canGenerate}
            depth={depth}
            onSetDepth={onSetDepth}
            onGenerate={() => generate()}
            onAddActionItem={addActionItem}
            onDeleteActionItem={deleteActionItem}
            onExportPdf={exportPdf}
            onEmail={() => setEmailOpen(true)}
            exporting={exporting}
            scratch={scratch}
            onScratch={onScratch}
            onRevealFiles={() => commands.revealNoteFiles(noteId).catch(() => {})}
            onRetranscribe={retranscribe}
            canRetranscribe={!!note?.audioPath}
            retranscribing={retx}
          />
        </div>
      ) : (
        <Transcript segments={displaySegments} partial="" recording={isRecording} />
      )}

      {emailOpen && note && (
        <EmailModal note={note} onClose={() => setEmailOpen(false)} />
      )}
    </div>
  );
}
