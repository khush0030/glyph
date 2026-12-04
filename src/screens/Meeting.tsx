import { useCallback, useEffect, useRef, useState } from "react";
import { Seg, Btn, LevelMeter, RecDot, Spinner, Banner } from "../components/ui";
import { TrashIcon } from "../components/Icons";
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
  level = 0,
  reconnecting = false,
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
  /** Live input level 0..1 for the meter (optional). */
  level?: number;
  /** The audio helper is restarting; recording resumes on its own. */
  reconnecting?: boolean;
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
          settings.cloud_fallback === "on",
          noteId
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
          fallback,
          noteId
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

  const langIdx = Math.max(0, ["auto", "hi", "en"].indexOf(settings.stt_language));
  const created = note ? new Date(note.createdAt) : null;
  const meta = [
    created?.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" }),
    created?.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }),
    note && note.durationSec > 0 ? `${Math.max(1, Math.round(note.durationSec / 60))} min` : null,
    note?.audioPath ? "Audio saved on this Mac" : "Saved on this Mac",
  ].filter(Boolean);

  return (
    <article className="animate-fade">
      {/* Metadata line + quiet utilities */}
      <div className="flex items-center justify-between gap-4 mb-3 min-h-[28px]">
        <div className="text-small text-faint truncate">{meta.join("  ·  ")}</div>
        <div className="flex items-center gap-2 shrink-0">
          <Seg
            title="Transcription language"
            options={["Auto", <span className="dev">हिं</span>, "EN"]}
            value={langIdx}
            onChange={(i) => setSetting("stt_language", ["auto", "hi", "en"][i])}
          />
          {!isRecording && !transcribing &&
            (confirmingDelete ? (
              <span className="flex items-center gap-1">
                <Btn sm variant="ghost" onClick={() => setConfirmingDelete(false)}>
                  Cancel
                </Btn>
                <Btn sm variant="danger" onClick={remove} title="You can restore it from Notes › Recently deleted">
                  Move to Recently deleted
                </Btn>
              </span>
            ) : (
              <button
                type="button"
                onClick={() => setConfirmingDelete(true)}
                disabled={isBusy}
                title="Delete meeting"
                aria-label="Delete meeting"
                className="grid place-items-center w-[28px] h-[28px] rounded-[7px] text-faint hover:text-rec hover:bg-rec-soft disabled:opacity-40 transition-colors"
              >
                <TrashIcon className="w-[15px] h-[15px]" />
              </button>
            ))}
        </div>
      </div>

      <input
        value={title}
        onChange={(e) => onTitle(e.target.value)}
        spellCheck={false}
        placeholder="Untitled meeting"
        aria-label="Meeting title"
        className="font-serif text-display text-ink border-none bg-transparent w-full outline-none placeholder:text-faint/70 focus-visible:outline-none"
      />

      {/* Live capture panel: the visible consent indicator while recording. */}
      {isRecording && (
        <div role="status" aria-live="polite" className="mt-6 rounded-rl border border-rec/20 bg-rec-soft/60 px-5 py-4 flex items-center gap-5">
          <div className="flex items-center gap-3">
            <RecDot size={10} />
            <div>
              <div className="text-[14px] font-medium text-rec">
                {reconnecting ? "Reconnecting audio…" : "Recording"}
              </div>
              <div className="text-micro text-muted mt-[1px]">Microphone + system audio</div>
            </div>
          </div>
          <LevelMeter level={level} bars={28} className="flex-1 h-[22px] justify-center" />
          <div className="font-serif text-[25px] tabular-nums text-ink w-[76px] text-right">{fmt(elapsed)}</div>
          <RecordButton onStop={onStop} />
        </div>
      )}
      {isRecording && disclosureOn && (
        <p className="mt-3 text-small text-muted">
          Everyone on this call should know it is being recorded and transcribed.
        </p>
      )}
      {(transcribing || retx) && (
        <div role="status" className="mt-6 rounded-rl border border-line bg-surface px-5 py-4 flex items-center gap-3 text-[14px] text-prose">
          <Spinner className="w-4 h-4 text-indigo" />
          {statusMsg || (retx ? "Re-transcribing…" : "Transcribing your meeting…")}
          <span className="ml-auto text-micro text-faint">You can keep working; Glyph will finish in the background.</span>
        </div>
      )}
      {recError && !isRecording && (
        <Banner tone="error" className="mt-6">
          {recError}
        </Banner>
      )}

      {/* Notes / Transcript toggle */}
      <div className="flex items-center gap-1 mt-8 mb-7 border-b border-line-soft" role="tablist">
        {(["notes", "transcript"] as Tab[]).map((t) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={tab === t}
            onClick={() => setTab(t)}
            className={`relative -mb-px px-1 mr-5 pb-[10px] text-[14px] transition-colors border-b-[1.5px] ${
              tab === t ? "text-ink font-medium border-ink" : "text-faint border-transparent hover:text-muted"
            }`}
          >
            {t === "notes" ? "Notes" : "Transcript"}
            {t === "transcript" && displaySegments.length > 0 && (
              <span className="ml-[6px] text-micro text-faint tabular-nums">{displaySegments.length}</span>
            )}
          </button>
        ))}
      </div>

      {tab === "notes" ? (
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
          live={isRecording}
        />
      ) : (
        <Transcript
          segments={displaySegments}
          partial=""
          recording={isRecording}
          names={note?.generated?.speakers ?? {}}
          onRename={
            note?.generated
              ? async (label, name) => {
                  await commands.setSpeakerName(noteId, label, name);
                  await reload();
                }
              : undefined
          }
        />
      )}

      {emailOpen && note && <EmailModal note={note} onClose={() => setEmailOpen(false)} />}
    </article>
  );
}
