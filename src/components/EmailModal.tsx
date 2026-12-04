import { useEffect, useState } from "react";
import { Btn, Modal, Field, Banner } from "./ui";
import { DocIcon } from "./Icons";
import { commands, type NoteDetail } from "../lib/ipc";
import { buildNotePdfBase64 } from "../lib/pdf";

// Emails the meeting notes (PDF attached) to attendees via Gmail. Recipients are
// prefilled from the linked calendar event when we can match it by title, and
// freely editable. Sending uses the same Google connection as Calendar.
export default function EmailModal({
  note,
  onClose,
}: {
  note: NoteDetail;
  onClose: () => void;
}) {
  const title = note.title.trim() || "Untitled meeting";
  const [accounts, setAccounts] = useState<string[]>([]);
  const [from, setFrom] = useState("");
  const [recipients, setRecipients] = useState<string[]>([]);
  const [draft, setDraft] = useState("");
  const [subject, setSubject] = useState(`Notes: ${title}`);
  const [body, setBody] = useState(
    `Hi,\n\nPlease find the notes from "${title}" attached as a PDF.${
      note.generated?.summary ? `\n\n${note.generated.summary}` : ""
    }\n\nBest,`
  );
  const [loadingAttendees, setLoadingAttendees] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);

  // Connected accounts for the "From" picker.
  useEffect(() => {
    let live = true;
    commands
      .calendarAccounts()
      .then((accts) => {
        if (!live) return;
        setAccounts(accts);
        setFrom((f) => f || accts[0] || "");
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);

  // Best-effort prefill from the calendar (past/upcoming title match).
  useEffect(() => {
    let live = true;
    commands
      .calendarAttendees(title)
      .then((emails) => {
        if (live && emails.length) setRecipients((r) => dedupe([...r, ...emails]));
      })
      .catch(() => {})
      .finally(() => live && setLoadingAttendees(false));
    return () => {
      live = false;
    };
  }, [title]);

  function addDraft() {
    const parts = draft
      .split(/[,\s]+/)
      .map((s) => s.trim())
      .filter((s) => s.includes("@"));
    if (parts.length) setRecipients((r) => dedupe([...r, ...parts]));
    setDraft("");
  }

  function remove(email: string) {
    setRecipients((r) => r.filter((e) => e !== email));
  }

  async function send() {
    const to = dedupe([...recipients, ...draft.split(/[,\s]+/).map((s) => s.trim())]).filter((s) =>
      s.includes("@")
    );
    if (to.length === 0) {
      setError("Add at least one recipient email.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const pdf = buildNotePdfBase64(note);
      const filename = `${slug(title)}-notes.pdf`;
      await commands.gmailSend(from, to, subject, body, pdf, filename);
      setDone(true);
      setTimeout(onClose, 1100);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal
      title="Email the notes"
      onClose={onClose}
      footer={
        <>
          <span className="text-micro text-faint">Sent from your Gmail. Glyph keeps no copy.</span>
          <span className="flex items-center gap-2">
            <Btn variant="ghost" onClick={onClose}>
              Cancel
            </Btn>
            <Btn variant="primary" onClick={send} disabled={busy || done}>
              {done ? "Sent" : busy ? "Sending…" : "Send"}
            </Btn>
          </span>
        </>
      }
    >
      {accounts.length > 1 && (
        <Field label="From">
          <select aria-label="Send from account" value={from} onChange={(e) => setFrom(e.target.value)} className="field">
            {accounts.map((a) => (
              <option key={a} value={a}>
                {a}
              </option>
            ))}
          </select>
        </Field>
      )}

      <Field label="To" hint={loadingAttendees ? "Looking up attendees in your calendar…" : "Press Enter or comma to add someone."}>
        <div className="flex flex-wrap items-center gap-[6px] bg-surface border border-line rounded-[8px] px-2 py-[5px] focus-within:border-indigo/60 focus-within:shadow-[0_0_0_3px_rgb(var(--c-indigo)/0.14)] transition-[border-color,box-shadow]">
          {recipients.map((e) => (
            <span key={e} className="inline-flex items-center gap-[5px] text-[13.5px] bg-sunken text-ink rounded-full pl-[10px] pr-[5px] py-[2px]">
              {e}
              <button
                type="button"
                onClick={() => remove(e)}
                className="w-4 h-4 rounded-full text-faint hover:text-ink hover:bg-line leading-none"
                aria-label={`Remove ${e}`}
              >
                ×
              </button>
            </span>
          ))}
          <input
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === ",") {
                e.preventDefault();
                addDraft();
              }
            }}
            onBlur={addDraft}
            placeholder={recipients.length ? "Add another…" : "name@company.com"}
            aria-label="Add recipient"
            className="flex-1 min-w-[140px] bg-transparent border-none outline-none py-[3px] px-1 text-[14.5px] text-ink placeholder:text-faint"
          />
        </div>
      </Field>

      <Field label="Subject">
        <input aria-label="Email subject" value={subject} onChange={(e) => setSubject(e.target.value)} className="field" />
      </Field>

      <Field label="Message">
        <textarea
          aria-label="Email message"
          value={body}
          onChange={(e) => setBody(e.target.value)}
          className="field min-h-[130px] leading-[1.55] resize-none"
        />
      </Field>

      <div className="flex items-center gap-2 text-small text-muted">
        <span className="inline-flex items-center gap-[6px] bg-sunken rounded-[7px] px-[9px] py-[5px] text-ink">
          <DocIcon className="w-[14px] h-[14px] text-rec" /> {slug(title)}-notes.pdf
        </span>
        <span>attached</span>
      </div>

      {error && <Banner tone="error" className="mt-4">{error}</Banner>}
    </Modal>
  );
}

function dedupe(arr: string[]): string[] {
  return Array.from(new Set(arr.map((s) => s.trim()).filter(Boolean)));
}

function slug(title: string): string {
  const s = title
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
  return s || "meeting";
}
