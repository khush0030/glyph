import { useState, type ReactNode } from "react";
import ActionItems from "./ActionItems";
import { Btn, Seg, Banner, Skeleton, Spinner } from "./ui";
import { ChevronDownIcon, FolderIcon, RefreshIcon, SparkleIcon, DocIcon, MailIcon } from "./Icons";
import { isDevanagari } from "../lib/useTranscript";
import type { StoredActionItem, NotesDepth } from "../lib/ipc";

export interface GeneratedDisplay {
  summary: string;
  keyPoints: string[];
  decisions: string[];
  openQuestions: string[];
  model: string;
}

// The AI-cleaned notes, styled to read like a calm Granola-style document: a
// short summary leads (clamped if long), everything else lives in collapsible
// sections, and the page runs full-width (no sidebar) so the content breathes.
export default function NotesView({
  generated,
  actionItems,
  generating,
  error,
  canGenerate,
  depth,
  onSetDepth,
  onGenerate,
  onAddActionItem,
  onDeleteActionItem,
  onExportPdf,
  onEmail,
  exporting,
  scratch,
  onScratch,
  onRevealFiles,
  onRetranscribe,
  canRetranscribe,
  retranscribing,
  live = false,
}: {
  generated: GeneratedDisplay | null;
  actionItems: StoredActionItem[];
  generating: boolean;
  error: string | null;
  canGenerate: boolean;
  depth: NotesDepth;
  onSetDepth: (d: NotesDepth) => void;
  onGenerate: () => void;
  onAddActionItem: (text: string) => void;
  onDeleteActionItem: (id: string) => void;
  onExportPdf: () => void;
  onEmail: () => void;
  exporting: boolean;
  scratch: string;
  onScratch: (v: string) => void;
  onRevealFiles: () => void;
  onRetranscribe: () => void;
  canRetranscribe: boolean;
  retranscribing: boolean;
  /** True while this meeting is being recorded: show only the scratchpad. */
  live?: boolean;
}) {
  const [open, setOpen] = useState<Record<string, boolean>>({
    key: true,
    decisions: false,
    questions: false,
    actions: true,
    scratch: live || scratch.trim().length > 0,
  });
  const [summaryExpanded, setSummaryExpanded] = useState(false);
  const toggle = (k: string) => setOpen((o) => ({ ...o, [k]: !o[k] }));

  const depthToggle = (
    <Seg
      title="How detailed the AI notes are"
      options={["Concise", "Detailed"]}
      value={depth === "detailed" ? 1 : 0}
      onChange={(i) => onSetDepth(i === 1 ? "detailed" : "concise")}
    />
  );

  const link = "text-[13px] text-muted hover:text-ink inline-flex items-center gap-[6px] disabled:opacity-40";
  const utilities = (
    <div className="flex items-center gap-4">
      <button type="button" onClick={onRevealFiles} className={link}>
        <FolderIcon className="w-[14px] h-[14px]" /> Show files
      </button>
      {canRetranscribe && (
        <button type="button" onClick={onRetranscribe} disabled={retranscribing} className={link}>
          <RefreshIcon className="w-[14px] h-[14px]" />
          {retranscribing ? "Re-transcribing…" : "Re-transcribe"}
        </button>
      )}
    </div>
  );

  // Your own notes, typed during the meeting. Folded into the AI notes.
  const scratchBlock = (
    <section className="mt-2">
      <button
        type="button"
        onClick={() => toggle("scratch")}
        aria-expanded={open.scratch}
        className="w-full flex items-center gap-2 py-3 group text-left"
      >
        <h3 className="font-serif text-heading text-ink">Your notes</h3>
        <ChevronDownIcon
          className={`w-[14px] h-[14px] text-faint group-hover:text-muted transition-transform ${open.scratch ? "" : "-rotate-90"}`}
        />
      </button>
      {open.scratch && (
        <textarea
          value={scratch}
          onChange={(e) => onScratch(e.target.value)}
          placeholder="Type anything during the meeting. Glyph folds it into the notes."
          className="w-full min-h-[120px] rounded-r border border-line-soft bg-surface/70 px-4 py-3 font-serif text-[16.5px] leading-[1.65] text-prose resize-none outline-none placeholder:text-faint focus:border-line focus:bg-surface transition-colors"
        />
      )}
    </section>
  );

  if (generating) {
    return (
      <div className="pt-1" role="status">
        <div className="inline-flex items-center gap-2 text-[13.5px] text-muted mb-6">
          <Spinner className="w-[14px] h-[14px] text-indigo" />
          Reading the transcript and writing your notes…
        </div>
        <Skeleton lines={[94, 88, 97, 60]} />
        <div className="h-8" />
        <Skeleton lines={[40, 82, 76]} />
      </div>
    );
  }

  if (error) {
    return (
      <Banner tone="error" action={<Btn sm onClick={onGenerate}>Try again</Btn>}>
        Couldn’t write the notes. {error}
      </Banner>
    );
  }

  if (!generated && live) {
    return <div>{scratchBlock}</div>;
  }

  if (!generated) {
    return (
      <div>
        <div className="rounded-rl border border-dashed border-line px-7 py-7 mb-6">
          <div className="flex items-start gap-4">
            <SparkleIcon className="w-5 h-5 text-indigo mt-[3px] shrink-0" />
            <div className="flex-1">
              <h3 className="font-serif text-heading text-ink">No notes yet</h3>
              <p className="text-[14.5px] text-muted mt-1 mb-4 max-w-[460px]">
                {canGenerate
                  ? "Turn the transcript and your own notes into a summary, key points, decisions and action items."
                  : "Record the meeting or type a few notes below, then let Glyph write it up."}
              </p>
              <Btn variant="primary" onClick={onGenerate} disabled={!canGenerate}>
                Write notes
              </Btn>
            </div>
          </div>
        </div>
        {scratchBlock}
      </div>
    );
  }

  const longSummary = generated.summary.length > 420;

  return (
    <div className="animate-fade selectable">
      {generated.summary && (
        <section className="mb-8">
          <p
            className={`font-serif text-[19px] leading-[1.65] text-ink ${
              !summaryExpanded && longSummary ? "line-clamp-5" : ""
            } ${isDevanagari(generated.summary) ? "dev" : ""}`}
          >
            {generated.summary}
          </p>
          {longSummary && (
            <button
              type="button"
              onClick={() => setSummaryExpanded((v) => !v)}
              className="mt-2 text-[13.5px] text-muted hover:text-ink"
            >
              {summaryExpanded ? "Show less" : "Read more"}
            </button>
          )}
        </section>
      )}

      <CollapsibleSection label="Key points" count={generated.keyPoints.length} open={open.key} onToggle={() => toggle("key")}>
        <BulletList items={generated.keyPoints} />
      </CollapsibleSection>

      <CollapsibleSection label="Decisions" count={generated.decisions.length} open={open.decisions} onToggle={() => toggle("decisions")}>
        <BulletList items={generated.decisions} />
      </CollapsibleSection>

      <CollapsibleSection label="Open questions" count={generated.openQuestions.length} open={open.questions} onToggle={() => toggle("questions")}>
        <BulletList items={generated.openQuestions} />
      </CollapsibleSection>

      <CollapsibleSection label="Action items" count={actionItems.length} open={open.actions} onToggle={() => toggle("actions")} always>
        <ActionItems
          items={actionItems.map((a) => ({ id: a.id, text: a.text, assignee: a.assignee, dueHint: a.dueHint }))}
          onAdd={onAddActionItem}
          onDelete={onDeleteActionItem}
        />
      </CollapsibleSection>

      {scratchBlock}

      <div className="mt-10 pt-4 border-t border-line-soft flex items-center justify-between gap-3">
        <div className="flex items-center gap-4">
          {utilities}
        </div>
        <div className="flex items-center gap-2">
          <button type="button" onClick={onGenerate} className={link}>
            <SparkleIcon className="w-[14px] h-[14px]" /> Rewrite
          </button>
          {depthToggle}
          <Btn onClick={onExportPdf} disabled={exporting}>
            <DocIcon className="w-[14px] h-[14px]" /> {exporting ? "Exporting…" : "PDF"}
          </Btn>
          <Btn variant="primary" onClick={onEmail}>
            <MailIcon className="w-[14px] h-[14px]" /> Email notes
          </Btn>
        </div>
      </div>
    </div>
  );
}

function CollapsibleSection({
  label,
  count,
  open,
  onToggle,
  children,
  always = false,
}: {
  label: string;
  count: number;
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
  /** Render even when empty (e.g. action items, which can be added by hand). */
  always?: boolean;
}) {
  if (count === 0 && !always) return null;
  return (
    <section className="mb-5">
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        className="w-full flex items-center gap-2 py-2 group text-left"
      >
        <h3 className="font-serif text-heading text-ink">{label}</h3>
        {count > 0 && <span className="text-micro text-faint tabular-nums mt-[3px]">{count}</span>}
        <ChevronDownIcon
          className={`w-[14px] h-[14px] text-faint opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100 transition-all ${open ? "" : "-rotate-90 opacity-100"}`}
        />
      </button>
      {open && <div className="pt-1 pb-2">{children}</div>}
    </section>
  );
}

function BulletList({ items }: { items: string[] }) {
  return (
    <ul className="list-none space-y-[9px]">
      {items.map((t, i) => (
        <li
          key={i}
          className={`font-serif text-[17px] leading-[1.6] text-prose pl-[18px] relative before:content-[''] before:absolute before:left-[2px] before:top-[0.72em] before:w-[5px] before:h-[1.5px] before:rounded-full before:bg-faint ${
            isDevanagari(t) ? "dev text-[16px]" : ""
          }`}
        >
          {t}
        </li>
      ))}
    </ul>
  );
}
