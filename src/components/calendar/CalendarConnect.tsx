import { useEffect, useState, type ReactNode } from "react";
import { commands, type AppleCalendarAccess, type CalendarSourceInfo } from "../../lib/ipc";
import { friendlyError } from "../../lib/useCalendar";

// Guided "Connect a calendar" wizard. Three ways in, simplest first:
//   1. Mac Calendar  — one permission click (EventKit).
//   2. Calendar link — paste a secret iCal/ICS address (Google/Outlook/iCloud).
//   3. Google sign-in — bring-your-own OAuth client; needed for Gmail sending.
// Self-contained modal with plain structure so it can be restyled freely.

export type ConnectMode = "choose" | "apple" | "ics" | "google";

type Provider = "google" | "outlook" | "icloud";

const btn =
  "text-[13px] font-semibold rounded-[10px] px-[14px] py-[9px] border transition-colors disabled:opacity-40";
const primary = `${btn} border-indigo bg-indigo text-white hover:bg-indigo-deep`;
const secondary = `${btn} border-line bg-surface text-ink hover:border-faint`;
const input =
  "w-full text-[13px] border border-line rounded-[9px] px-[11px] py-[9px] bg-surface outline-none focus:border-indigo";

function open(url: string) {
  commands.calendarOpenUrl(url).catch((e) => console.error("open url failed", e));
}

function OpenLink({ url, children }: { url: string; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={() => open(url)}
      className="text-indigo font-semibold underline underline-offset-2 hover:no-underline"
    >
      {children} ↗
    </button>
  );
}

function Copy({ text }: { text: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      type="button"
      onClick={() => {
        navigator.clipboard
          .writeText(text)
          .then(() => {
            setDone(true);
            setTimeout(() => setDone(false), 1500);
          })
          .catch(() => {});
      }}
      className="inline-flex items-center gap-1 text-[12px] font-semibold border border-line rounded-[7px] px-[7px] py-[2px] ml-1 hover:border-faint"
    >
      <code>{text}</code> {done ? "Copied" : "Copy"}
    </button>
  );
}

function Steps({ children }: { children: ReactNode }) {
  return <ol className="flex flex-col gap-[10px] my-3">{children}</ol>;
}

function Step({ n, children }: { n: number; children: ReactNode }) {
  return (
    <li className="flex gap-3 text-[13px] leading-[1.5]">
      <span className="shrink-0 w-[22px] h-[22px] rounded-full bg-line-soft text-[12px] font-bold grid place-items-center">
        {n}
      </span>
      <div className="min-w-0">{children}</div>
    </li>
  );
}

function Note({ tone = "info", children }: { tone?: "info" | "warn" | "error"; children: ReactNode }) {
  const cls =
    tone === "warn"
      ? "text-amber bg-amber-soft"
      : tone === "error"
        ? "text-rec bg-rec-soft"
        : "text-muted bg-line-soft";
  return <div className={`px-3 py-[9px] rounded-[9px] text-[12.5px] leading-[1.45] my-2 ${cls}`}>{children}</div>;
}

function Choice({
  title,
  badge,
  desc,
  onClick,
}: {
  title: string;
  badge?: string;
  desc: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="text-left border border-line rounded-[12px] px-4 py-[13px] hover:border-indigo bg-surface"
    >
      <div className="flex items-center gap-2 text-[14px] font-semibold">
        {title}
        {badge && (
          <span className="text-[11px] font-bold text-green bg-green-soft rounded-[20px] px-2 py-[1px]">{badge}</span>
        )}
      </div>
      <div className="text-[12.5px] text-muted mt-[3px] leading-[1.45]">{desc}</div>
    </button>
  );
}

// ---- Mac Calendar -------------------------------------------------------------

function AppleFlow({ onDone }: { onDone: (msg: string) => void }) {
  const [access, setAccess] = useState<AppleCalendarAccess | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const check = () => commands.calendarAppleAccess().then(setAccess).catch(() => setAccess(null));
  useEffect(() => {
    check();
    // Re-check when the user comes back from System Settings.
    window.addEventListener("focus", check);
    return () => window.removeEventListener("focus", check);
  }, []);

  async function allow() {
    setBusy(true);
    setError(null);
    try {
      const a = await commands.calendarAppleEnable();
      setAccess(a);
      if (a === "granted") onDone("Mac Calendar connected. Your meetings will appear in a moment.");
    } catch (e) {
      setError(friendlyError(e));
    } finally {
      setBusy(false);
    }
  }

  const blocked = access === "denied" || access === "restricted";
  return (
    <div>
      <p className="text-[13px] text-muted leading-[1.5]">
        Glyph reads the meetings already in the Calendar app on this Mac, including Google, Outlook/Exchange
        and iCloud calendars you've added there. Nothing to copy or paste, nothing expires.
      </p>
      <Steps>
        <Step n={1}>
          Make sure your work calendar shows up in the <b>Calendar</b> app. If it doesn't, open Calendar →
          <b> Settings → Accounts</b> → <b>+</b> and sign in to Google, Microsoft Exchange or iCloud.
        </Step>
        <Step n={2}>
          Click <b>Allow access</b> below, then <b>Allow Full Access</b> in the macOS prompt.
        </Step>
      </Steps>
      {blocked && (
        <Note tone="warn">
          macOS is blocking calendar access for Glyph. Open <b>System Settings → Privacy &amp; Security →
          Calendars</b>, switch Glyph on and choose <b>Full Access</b>, then come back here.
          <div className="mt-2">
            <button type="button" className={secondary} onClick={() => commands.calendarOpenPrivacy()}>
              Open System Settings
            </button>
          </div>
        </Note>
      )}
      {error && <Note tone="error">{error}</Note>}
      <div className="flex gap-2 mt-3">
        <button type="button" className={primary} disabled={busy} onClick={allow}>
          {busy ? "Waiting for macOS…" : access === "granted" ? "Connect Mac Calendar" : blocked ? "Check again" : "Allow access"}
        </button>
      </div>
    </div>
  );
}

// ---- Calendar link (ICS) -----------------------------------------------------------

const PROVIDERS: { id: Provider; label: string }[] = [
  { id: "google", label: "Google" },
  { id: "outlook", label: "Outlook / Microsoft 365" },
  { id: "icloud", label: "iCloud" },
];

function ProviderSteps({ p }: { p: Provider }) {
  if (p === "google")
    return (
      <>
        <Steps>
          <Step n={1}>
            Open <OpenLink url="https://calendar.google.com/calendar/r/settings">Google Calendar settings</OpenLink>{" "}
            (signed in to the account you want).
          </Step>
          <Step n={2}>
            In the left column under <b>Settings for my calendars</b>, click your calendar (usually your name).
          </Step>
          <Step n={3}>
            Click <b>Integrate calendar</b>, scroll to <b>Secret address in iCal format</b>, click the copy icon.
          </Step>
          <Step n={4}>Paste it below.</Step>
        </Steps>
        <Note>
          Treat this address like a password: anyone with it can see your calendar. If you don't see it, your
          company admin may have turned it off. Use <b>Mac Calendar</b> instead.
        </Note>
      </>
    );
  if (p === "outlook")
    return (
      <>
        <Steps>
          <Step n={1}>
            Open Outlook calendar sharing settings:{" "}
            <OpenLink url="https://outlook.office.com/calendar/options/calendar/SharedCalendars">work or school</OpenLink>{" "}
            or <OpenLink url="https://outlook.live.com/calendar/0/options/calendar/SharedCalendars">personal</OpenLink>.
          </Step>
          <Step n={2}>
            Under <b>Publish a calendar</b>, pick <b>Calendar</b> and <b>Can view all details</b>, then click{" "}
            <b>Publish</b>.
          </Step>
          <Step n={3}>
            Click the <b>ICS</b> link and choose <b>Copy link</b>.
          </Step>
          <Step n={4}>Paste it below.</Step>
        </Steps>
        <Note>Outlook can take a few minutes to show changes through this link.</Note>
      </>
    );
  return (
    <>
      <Steps>
        <Step n={1}>
          Open <OpenLink url="https://www.icloud.com/calendar/">iCloud Calendar</OpenLink> in your browser.
        </Step>
        <Step n={2}>
          Next to your calendar in the sidebar, click the share icon and tick <b>Public Calendar</b>.
        </Step>
        <Step n={3}>
          Click <b>Copy Link</b> and paste it below.
        </Step>
      </Steps>
      <Note>
        iCloud has no private link: anyone with it can see your events. On a Mac, <b>Mac Calendar</b> is the more
        private choice.
      </Note>
    </>
  );
}

function IcsFlow({ replaceId, onDone }: { replaceId?: string; onDone: (msg: string) => void }) {
  const [provider, setProvider] = useState<Provider>("google");
  const [url, setUrl] = useState("");
  const [label, setLabel] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function connect() {
    setBusy(true);
    setError(null);
    try {
      const src: CalendarSourceInfo = replaceId
        ? await commands.calendarUpdateIcs(replaceId, url)
        : await commands.calendarAddIcs(url, label || undefined);
      const n = src.eventCount ?? 0;
      onDone(`Connected “${src.label}”. Found ${n} meeting${n === 1 ? "" : "s"} in the next 2 weeks.`);
    } catch (e) {
      setError(friendlyError(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div>
      <p className="text-[13px] text-muted leading-[1.5]">
        Paste your calendar's private address. Glyph only reads it, and it keeps working without signing in again.
      </p>
      <div className="flex gap-[6px] mt-3" role="tablist">
        {PROVIDERS.map((p) => (
          <button
            key={p.id}
            type="button"
            role="tab"
            aria-selected={provider === p.id}
            onClick={() => setProvider(p.id)}
            className={`text-[12.5px] font-semibold rounded-[8px] px-[10px] py-[6px] border ${
              provider === p.id ? "border-indigo text-indigo" : "border-line text-muted"
            }`}
          >
            {p.label}
          </button>
        ))}
      </div>
      <ProviderSteps p={provider} />
      <label className="block text-[12.5px] font-semibold mt-3 mb-1">Calendar address</label>
      <input
        className={input}
        placeholder="https://… or webcal://…"
        value={url}
        onChange={(e) => setUrl(e.target.value)}
        autoFocus
        spellCheck={false}
      />
      {!replaceId && (
        <>
          <label className="block text-[12.5px] font-semibold mt-3 mb-1">Name (optional)</label>
          <input
            className={input}
            placeholder="e.g. Work"
            value={label}
            onChange={(e) => setLabel(e.target.value)}
          />
        </>
      )}
      {error && <Note tone="error">{error}</Note>}
      <div className="flex gap-2 mt-3">
        <button type="button" className={primary} disabled={busy || !url.trim()} onClick={connect}>
          {busy ? "Checking the address…" : replaceId ? "Save new address" : "Connect"}
        </button>
      </div>
    </div>
  );
}

// ---- Google sign-in (bring your own OAuth client) -----------------------------------

function GoogleFlow({ onDone }: { onDone: (msg: string) => void }) {
  const [hasClient, setHasClient] = useState(false);
  const [editing, setEditing] = useState(false);
  const [clientId, setClientId] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    commands
      .credentialStatus()
      .then((st) => setHasClient(st.some((s) => s.id === "google_oauth_client_id" && s.present)))
      .catch(() => {});
  }, []);

  async function signIn() {
    setBusy(true);
    setError(null);
    try {
      if (!hasClient || editing) {
        const id = clientId.trim();
        if (!id.endsWith(".apps.googleusercontent.com")) {
          throw new Error("The client ID should end in .apps.googleusercontent.com. Copy it again from step 6.");
        }
        if (!secret.trim()) throw new Error("Paste the client secret from step 6 too.");
        await commands.setCredential("google_oauth_client_id", id);
        await commands.setCredential("google_oauth_client_secret", secret.trim());
        setHasClient(true);
        setEditing(false);
      }
      await commands.calendarConnect();
      onDone("Google account connected. Your meetings will appear in a moment.");
    } catch (e) {
      setError(friendlyError(e));
    } finally {
      setBusy(false);
    }
  }

  const showForm = !hasClient || editing;
  return (
    <div>
      <p className="text-[13px] text-muted leading-[1.5]">
        Google needs you to create your own free sign-in app once (about 10 minutes). Do this only if you want to
        email notes from Gmail; for just seeing meetings, <b>Mac Calendar</b> or a <b>Calendar link</b> is quicker.
      </p>
      {showForm && (
        <Steps>
          <Step n={1}>
            <OpenLink url="https://console.cloud.google.com/projectcreate">Create a Google Cloud project</OpenLink>.
            Name it <Copy text="Glyph" /> and click <b>Create</b>. Make sure it's selected at the top of the page.
          </Step>
          <Step n={2}>
            <OpenLink url="https://console.cloud.google.com/apis/library/calendar-json.googleapis.com">
              Enable the Google Calendar API
            </OpenLink>{" "}
            (click <b>Enable</b>). To email notes, also{" "}
            <OpenLink url="https://console.cloud.google.com/apis/library/gmail.googleapis.com">enable the Gmail API</OpenLink>.
          </Step>
          <Step n={3}>
            <OpenLink url="https://console.cloud.google.com/auth/overview">Open Google Auth Platform</OpenLink> and
            click <b>Get started</b>. App name <Copy text="Glyph" />, pick your email as support email,{" "}
            <b>Audience: External</b>, add your email as contact, agree, and click <b>Create</b>.
          </Step>
          <Step n={4}>
            <OpenLink url="https://console.cloud.google.com/auth/audience">Open Audience</OpenLink> and click{" "}
            <b>Publish app</b> → <b>Confirm</b>. The status must say <b>In production</b>.
            <Note tone="warn">
              Don't skip this. In <b>Testing</b> mode Google signs Glyph out every 7 days and your calendar stops
              syncing.
            </Note>
          </Step>
          <Step n={5}>
            <OpenLink url="https://console.cloud.google.com/auth/clients/create">Create an OAuth client</OpenLink>:
            Application type <b>Desktop app</b>, name <Copy text="Glyph" />, click <b>Create</b>.
          </Step>
          <Step n={6}>
            Copy the <b>Client ID</b> and <b>Client secret</b> from the dialog and paste them here:
            <input
              className={`${input} mt-2`}
              placeholder="Client ID (…apps.googleusercontent.com)"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
              spellCheck={false}
            />
            <input
              className={`${input} mt-2`}
              placeholder="Client secret (GOCSPX-…)"
              value={secret}
              onChange={(e) => setSecret(e.target.value)}
              spellCheck={false}
              type="password"
            />
          </Step>
          <Step n={7}>
            Click <b>Sign in with Google</b>. Google will warn that the app isn't verified; it's your own app, so
            click <b>Advanced</b> → <b>Go to Glyph</b>, tick every permission, and click <b>Continue</b>.
          </Step>
        </Steps>
      )}
      {!showForm && (
        <Note>
          Your Google sign-in app is saved.{" "}
          <button type="button" className="underline" onClick={() => setEditing(true)}>
            Replace client ID / secret
          </button>
          . When Google warns the app isn't verified, click <b>Advanced</b> → <b>Go to Glyph</b>.
        </Note>
      )}
      {error && <Note tone="error">{error}</Note>}
      <div className="flex gap-2 mt-3">
        <button type="button" className={primary} disabled={busy} onClick={signIn}>
          {busy ? "Waiting for Google in your browser…" : "Sign in with Google"}
        </button>
        {busy && (
          <button type="button" className={secondary} onClick={() => commands.calendarCancelConnect()}>
            Cancel
          </button>
        )}
      </div>
    </div>
  );
}

// ---- Wizard shell -----------------------------------------------------------------

const TITLES: Record<ConnectMode, string> = {
  choose: "Connect your calendar",
  apple: "Use Mac Calendar",
  ics: "Paste a calendar link",
  google: "Sign in with Google",
};

export default function CalendarConnect({
  initialMode = "choose",
  replaceIcsId,
  onClose,
  onConnected,
}: {
  initialMode?: ConnectMode;
  /** Replace the address of an existing (dead) ICS source. */
  replaceIcsId?: string;
  onClose: () => void;
  onConnected: () => void;
}) {
  const [mode, setMode] = useState<ConnectMode>(replaceIcsId ? "ics" : initialMode);
  const [done, setDone] = useState<string | null>(null);

  const finish = (msg: string) => {
    setDone(msg);
    onConnected();
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/30 grid place-items-center px-4 py-8 overflow-y-auto"
      role="dialog"
      aria-modal="true"
      aria-label={TITLES[mode]}
    >
      <div className="w-full max-w-[580px] bg-surface rounded-[16px] border border-line p-6 shadow-lg">
        <div className="flex items-center justify-between mb-3">
          <div className="flex items-center gap-2">
            {mode !== "choose" && !done && !replaceIcsId && (
              <button type="button" onClick={() => setMode("choose")} className="text-[13px] text-muted hover:text-ink">
                ← Back
              </button>
            )}
            <h2 className="text-[17px] font-bold">{done ? "You're connected" : TITLES[mode]}</h2>
          </div>
          <button type="button" onClick={onClose} className="text-[20px] leading-none text-faint hover:text-muted" aria-label="Close">
            ×
          </button>
        </div>

        {done ? (
          <div>
            <p className="text-[13.5px] leading-[1.5]">{done}</p>
            <p className="text-[12.5px] text-muted mt-2 leading-[1.5]">
              Meetings with a Zoom, Meet, Teams or Webex link will get a record prompt when they start.
            </p>
            <div className="flex gap-2 mt-4">
              <button type="button" className={primary} onClick={onClose}>
                Done
              </button>
              <button
                type="button"
                className={secondary}
                onClick={() => {
                  setDone(null);
                  setMode("choose");
                }}
              >
                Add another calendar
              </button>
            </div>
          </div>
        ) : mode === "choose" ? (
          <div className="flex flex-col gap-[10px]">
            <p className="text-[13px] text-muted leading-[1.5] mb-1">
              Glyph only reads your calendar to list meetings and offer to record calls. Pick one way; you can add
              more later.
            </p>
            <Choice
              title="Mac Calendar"
              badge="Recommended"
              desc="Use the calendars already in the Calendar app on this Mac (Google, Outlook, iCloud). One click, nothing expires."
              onClick={() => setMode("apple")}
            />
            <Choice
              title="Calendar link"
              desc="Paste a private calendar address from Google, Outlook or iCloud. About a minute, no sign-in."
              onClick={() => setMode("ics")}
            />
            <Choice
              title="Google sign-in (advanced)"
              desc="Needed only to email notes from Gmail. One-time setup of about 10 minutes."
              onClick={() => setMode("google")}
            />
          </div>
        ) : mode === "apple" ? (
          <AppleFlow onDone={finish} />
        ) : mode === "ics" ? (
          <IcsFlow replaceId={replaceIcsId} onDone={finish} />
        ) : (
          <GoogleFlow onDone={finish} />
        )}
      </div>
    </div>
  );
}
