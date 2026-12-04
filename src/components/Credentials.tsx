import { useState } from "react";
import { commands, type CredentialId } from "../lib/ipc";
import { Banner, Btn, Card, Pill } from "./ui";

interface Field {
  id: CredentialId;
  title: string;
  desc: string;
  placeholder: string;
  hint: string;
}

const FIELDS: Field[] = [
  {
    id: "sarvam_api_key",
    title: "Sarvam AI key",
    desc: "Turns recordings into text and writes your notes. One key does both. Needed for Cloud mode.",
    placeholder: "Paste your Sarvam API key",
    hint: "Get one free at dashboard.sarvam.ai, then open API keys.",
  },
  {
    id: "google_oauth_client_id",
    title: "Google client ID",
    desc: "Lets Glyph read your Google Calendar and send notes from Gmail. Optional.",
    placeholder: "…apps.googleusercontent.com",
    hint: "In console.cloud.google.com: Credentials › Create OAuth client › Desktop app.",
  },
  {
    id: "google_oauth_client_secret",
    title: "Google client secret",
    desc: "Comes with the client ID above. Google asks for both.",
    placeholder: "GOCSPX-…",
    hint: "Shown next to the client ID in the same Google Cloud screen.",
  },
];

export default function Credentials({
  status,
  available,
  error,
  onChanged,
}: {
  status: Record<string, boolean>;
  available: boolean;
  error?: string | null;
  onChanged: () => void;
}) {
  return (
    <div className="space-y-3">
      {!available && (
        <Banner tone="warn">
          Keys can only be saved in the Glyph app (the Keychain isn’t reachable from a browser preview).
        </Banner>
      )}
      {available && error && (
        <Banner tone="error">
          Glyph couldn’t open your Keychain ({error}). If macOS keeps rejecting your login password,
          reset the login keychain in Keychain Access and reopen Glyph.
        </Banner>
      )}
      <Card>
        {FIELDS.map((f) => (
          <CredentialCard key={f.id} field={f} present={!!status[f.id]} disabled={!available} onChanged={onChanged} />
        ))}
      </Card>
    </div>
  );
}

function CredentialCard({
  field,
  present,
  disabled,
  onChanged,
}: {
  field: Field;
  present: boolean;
  disabled: boolean;
  onChanged: () => void;
}) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [reveal, setReveal] = useState(false);

  async function save() {
    if (!value.trim()) return;
    setBusy(true);
    try {
      await commands.setCredential(field.id, value.trim());
      setValue("");
      onChanged();
    } finally {
      setBusy(false);
    }
  }

  async function clear() {
    setBusy(true);
    try {
      await commands.deleteCredential(field.id);
      onChanged();
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="px-5 py-4">
      <div className="flex items-start justify-between gap-6">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <span className="text-[13.5px] font-medium text-ink">{field.title}</span>
            {present ? <Pill tone="ok">Saved</Pill> : <Pill tone="off" dot={false}>Not added</Pill>}
          </div>
          <div className="text-small text-muted mt-[3px] max-w-[520px]">{field.desc}</div>
        </div>
      </div>
      <div className="flex items-center gap-2 mt-3">
        <div className="relative flex-1">
          <input
            type={reveal ? "text" : "password"}
            value={value}
            disabled={disabled || busy}
            onChange={(e) => setValue(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && save()}
            placeholder={present ? "Saved. Paste a new key to replace it" : field.placeholder}
            aria-label={field.title}
            spellCheck={false}
            className="field pr-14 font-mono text-[12.5px] placeholder:font-sans"
          />
          {value && (
            <button
              type="button"
              onClick={() => setReveal((r) => !r)}
              className="absolute right-2 top-1/2 -translate-y-1/2 text-micro text-muted hover:text-ink px-1"
            >
              {reveal ? "Hide" : "Show"}
            </button>
          )}
        </div>
        <Btn onClick={save} disabled={disabled || busy || !value.trim()} variant={value.trim() ? "primary" : "default"}>
          Save
        </Btn>
        {present && (
          <Btn variant="ghost" onClick={clear} disabled={disabled || busy}>
            Remove
          </Btn>
        )}
      </div>
      <div className="text-micro text-faint mt-2">{field.hint}</div>
    </div>
  );
}
