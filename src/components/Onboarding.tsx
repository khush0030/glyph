import { useCallback, useEffect, useState, type ReactNode } from "react";
import { commands, type Engine, type Permissions } from "../lib/ipc";
import { CalendarIcon, CheckIcon, MicIcon, SpeakerIcon, KeyIcon, LockIcon, ShieldIcon, SparkleIcon } from "./Icons";
import CalendarConnect from "./calendar/CalendarConnect";
import { BrandMark } from "./Brand";
import { Btn, Kbd, Pill, Seg } from "./ui";

// First-run guided setup. Five calm steps: welcome, permissions, how notes are
// written (cloud key or private), calendar (optional), ready. Every step can be
// skipped; everything is also reachable later from Settings.

const STEPS = ["Welcome", "Permissions", "AI", "Calendar", "Ready"] as const;

function PermRow({
  icon,
  title,
  desc,
  done,
  action,
}: {
  icon: ReactNode;
  title: string;
  desc: string;
  done: boolean;
  action: ReactNode;
}) {
  return (
    <div className="flex items-center gap-4 px-5 py-4">
      <div className={`w-9 h-9 rounded-[10px] grid place-items-center shrink-0 ${done ? "bg-green-soft text-green" : "bg-sunken text-muted"}`}>
        {done ? <CheckIcon className="w-[16px] h-[16px]" /> : icon}
      </div>
      <div className="flex-1 min-w-0">
        <div className="text-[14.5px] font-medium text-ink">{title}</div>
        <div className="text-small text-muted mt-[2px]">{desc}</div>
      </div>
      <div className="shrink-0">{done ? <Pill tone="ok">Allowed</Pill> : action}</div>
    </div>
  );
}

export default function Onboarding({ onDone }: { onDone: () => void }) {
  const [step, setStep] = useState(0);
  const [perms, setPerms] = useState<Permissions>({ mic: "undetermined", screen: "denied", accessibility: "denied" });
  const [calendar, setCalendar] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [key, setKey] = useState("");
  const [keySaved, setKeySaved] = useState(false);
  const [keyError, setKeyError] = useState<string | null>(null);
  // Processing engine: get_engine / set_engine are the single source of truth
  // (shared with Settings → Processing and the menu bar).
  const [engine, setEngineState] = useState<Engine>("local");
  useEffect(() => {
    commands.getEngine().then(setEngineState).catch(() => {});
  }, []);
  const chooseEngine = (e: Engine) => {
    setEngineState(e);
    commands.setEngine(e).then(setEngineState).catch(() => {});
  };

  const refresh = useCallback(async () => {
    try {
      const [p, cal, creds] = await Promise.all([
        commands.checkPermissions(),
        commands.calendarConnected().catch(() => false),
        commands.credentialStatus().catch(() => []),
      ]);
      setPerms(p);
      setCalendar(cal);
      if (creds.some((c) => c.id === "sarvam_api_key" && c.present)) setKeySaved(true);
    } catch (e) {
      console.error("permission check failed", e);
    }
  }, []);

  useEffect(() => {
    refresh();
    // Screen-recording is granted in System Settings, so re-check on return.
    const onFocus = () => refresh();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refresh]);

  async function requestMic() {
    setBusy("mic");
    try {
      if (perms.mic === "undetermined") setPerms(await commands.requestPermissions());
      else await commands.openPrivacySettings("microphone");
    } finally {
      setBusy(null);
    }
  }

  const [wizard, setWizard] = useState(false);

  async function saveKey() {
    if (!key.trim()) return;
    setBusy("key");
    setKeyError(null);
    try {
      await commands.setCredential("sarvam_api_key", key.trim());
      setKey("");
      setKeySaved(true);
    } catch (e) {
      setKeyError(String(e));
    } finally {
      setBusy(null);
    }
  }

  const micDone = perms.mic === "authorized";
  const screenDone = perms.screen === "granted";
  const axDone = perms.accessibility === "granted";
  const isLocal = engine !== "cloud";
  const last = step === STEPS.length - 1;
  const next = () => (last ? onDone() : setStep((s) => s + 1));

  let body: ReactNode;
  if (step === 0) {
    body = (
      <>
        <BrandMark size={44} />
        <h1 className="font-serif text-[41px] leading-[1.1] tracking-[-0.015em] text-ink mt-8">
          Meetings, written up
          <br />
          <span className="italic text-muted">while you listen.</span>
        </h1>
        <p className="text-[15.5px] text-muted mt-4 max-w-[440px] leading-[1.6]">
          Glyph records your calls, transcribes Hindi, English and Hinglish, and turns it all into
          clean notes and to-dos. Setup takes about two minutes.
        </p>
        <ul className="mt-8 space-y-3 text-[14.5px] text-prose">
          {[
            [LockIcon, "Your notes and recordings stay on this Mac."],
            [KeyIcon, "Runs on this Mac by default, or with your own AI key."],
            [ShieldIcon, "A clear recording indicator, every time."],
          ].map(([Icon, t], i) => {
            const I = Icon as typeof LockIcon;
            return (
              <li key={i} className="flex items-center gap-3">
                <I className="w-[16px] h-[16px] text-faint" />
                {t as string}
              </li>
            );
          })}
        </ul>
      </>
    );
  } else if (step === 1) {
    body = (
      <>
        <h1 className="font-serif text-title text-ink">Let Glyph hear the meeting</h1>
        <p className="text-[15px] text-muted mt-2 mb-7 max-w-[460px]">
          macOS asks you to allow two things. Glyph only listens while you are recording.
        </p>
        <div className="bg-surface border border-line rounded-rl shadow-card divide-y divide-line-soft">
          <PermRow
            icon={<MicIcon className="w-[17px] h-[17px]" />}
            title="Microphone"
            desc="Your voice, in person or on a call."
            done={micDone}
            action={
              <Btn sm variant="primary" onClick={requestMic} disabled={busy === "mic"}>
                {perms.mic === "denied" || perms.mic === "restricted" ? "Open Settings" : busy === "mic" ? "Asking…" : "Allow"}
              </Btn>
            }
          />
          <PermRow
            icon={<SpeakerIcon className="w-[17px] h-[17px]" />}
            title="System audio"
            desc="The other people on Zoom, Meet or Teams. Turn on Glyph under Screen & System Audio Recording, then reopen Glyph."
            done={screenDone}
            action={
              <Btn sm onClick={() => commands.openPermissionSettings()}>
                Open Settings
              </Btn>
            }
          />
          <PermRow
            icon={<ShieldIcon className="w-[17px] h-[17px]" />}
            title="Speaker names (optional)"
            desc="Lets Glyph read who is speaking in the Zoom and Teams apps. Turn on Glyph under Accessibility."
            done={axDone}
            action={
              <Btn
                sm
                onClick={async () => {
                  const p = await commands.requestAccessibility();
                  setPerms(p);
                  if (p.accessibility !== "granted") await commands.openPrivacySettings("accessibility");
                }}
              >
                Allow
              </Btn>
            }
          />
        </div>
      </>
    );
  } else if (step === 2) {
    body = (
      <>
        <h1 className="font-serif text-title text-ink">Where should meetings be processed?</h1>
        <p className="text-[15px] text-muted mt-2 mb-6 max-w-[470px]">
          Local runs transcription and notes entirely on this Mac. Cloud uses your own Sarvam AI key,
          so you pay them directly. Either way, transcripts and notes are in English and the words as
          spoken are kept.
        </p>
        <Seg
          options={["Local, on this Mac (recommended)", "Cloud"]}
          value={isLocal ? 0 : 1}
          onChange={(i) => chooseEngine(i === 0 ? "local" : "cloud")}
        />
        {isLocal ? (
          <div className="mt-6 text-small text-muted max-w-[460px] flex gap-3">
            <LockIcon className="w-4 h-4 mt-[1px] shrink-0 text-faint" />
            Nothing leaves your Mac. Glyph picks models for your Mac’s memory; download them in
            Settings › Processing (Ollama is needed for notes).
          </div>
        ) : keySaved ? (
          <div className="mt-6 flex items-center gap-3">
            <Pill tone="ok">Sarvam key saved in your Keychain</Pill>
            <button type="button" onClick={() => setKeySaved(false)} className="text-small text-muted hover:text-ink">
              Replace
            </button>
          </div>
        ) : (
          <div className="mt-6 max-w-[480px]">
            <label className="block text-[13px] font-medium text-muted mb-[6px]" htmlFor="ob-key">
              Sarvam AI key
            </label>
            <div className="flex gap-2">
              <input
                id="ob-key"
                type="password"
                value={key}
                onChange={(e) => setKey(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && saveKey()}
                placeholder="Paste your key"
                className="field font-mono text-[13.5px] placeholder:font-sans"
              />
              <Btn variant="primary" onClick={saveKey} disabled={!key.trim() || busy === "key"}>
                Save
              </Btn>
            </div>
            <div className="text-micro text-faint mt-2">
              Free to create at dashboard.sarvam.ai › API keys. Stored only in your Mac’s Keychain.
            </div>
            {keyError && <div className="text-small text-rec mt-2">{keyError}</div>}
          </div>
        )}
      </>
    );
  } else if (step === 3) {
    body = (
      <>
        <h1 className="font-serif text-title text-ink">Connect your calendar</h1>
        <p className="text-[15px] text-muted mt-2 mb-7 max-w-[460px]">
          Optional. Glyph shows what’s next and offers to record when a meeting starts. It never edits
          your calendar.
        </p>
        <div className="bg-surface border border-line rounded-rl shadow-card">
          <PermRow
            icon={<CalendarIcon className="w-[17px] h-[17px]" />}
            title="Calendar"
            desc="Mac Calendar, Google, Outlook or iCloud. You can add more later in Settings."
            done={calendar}
            action={
              <Btn sm onClick={() => setWizard(true)}>
                Connect
              </Btn>
            }
          />
        </div>
        {wizard && <CalendarConnect onClose={() => setWizard(false)} onConnected={refresh} />}
      </>
    );
  } else {
    body = (
      <>
        <div className="w-11 h-11 rounded-full bg-green-soft text-green grid place-items-center">
          <SparkleIcon className="w-5 h-5" />
        </div>
        <h1 className="font-serif text-title text-ink mt-6">You’re ready.</h1>
        <p className="text-[15px] text-muted mt-2 mb-7 max-w-[460px]">
          Start a recording any time. A red dot shows whenever Glyph is listening.
        </p>
        <div className="grid grid-cols-[auto_1fr] gap-x-5 gap-y-3 text-[14px] text-prose max-w-[360px]">
          <Kbd>⇧⌘R</Kbd> <span>Start or stop recording</span>
          <Kbd>⌘N</Kbd> <span>New blank note</span>
          <Kbd>⌘1–3</Kbd> <span>Home, Calendar, Notes</span>
          <Kbd>⌘,</Kbd> <span>Settings</span>
        </div>
      </>
    );
  }

  return (
    <div className="fixed inset-0 z-50 bg-bg flex flex-col">
      <div data-tauri-drag-region className="drag h-[44px] shrink-0" />
      <div className="flex-1 overflow-y-auto">
        <div key={step} className="max-w-[580px] mx-auto px-8 pt-[7vh] pb-10 animate-fade">
          {body}
        </div>
      </div>
      <footer className="shrink-0 border-t border-line-soft h-[68px]">
        <div className="max-w-[580px] h-full mx-auto px-8 flex items-center">
        <div className="flex items-center gap-[6px]" aria-label={`Step ${step + 1} of ${STEPS.length}`}>
          {STEPS.map((s, i) => (
            <span
              key={s}
              className={`h-[5px] rounded-full transition-all duration-300 ${i === step ? "w-5 bg-ink" : i < step ? "w-[5px] bg-muted" : "w-[5px] bg-line"}`}
            />
          ))}
        </div>
        <div className="ml-auto flex items-center gap-2">
          {step > 0 && (
            <Btn variant="ghost" onClick={() => setStep((s) => s - 1)}>
              Back
            </Btn>
          )}
          {!last && step > 0 && (
            <Btn variant="ghost" onClick={next}>
              Skip
            </Btn>
          )}
          <Btn variant="primary" onClick={next}>
            {step === 0 ? "Get started" : last ? "Open Glyph" : "Continue"}
          </Btn>
        </div>
        </div>
      </footer>
    </div>
  );
}
