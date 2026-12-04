import { useState, type ReactNode } from "react";
import PageHeader from "../components/PageHeader";
import { Card, SectionHead, Seg, Row, Btn, Pill, Banner } from "../components/ui";
import Credentials from "../components/Credentials";
import CalendarSources from "../components/calendar/CalendarSources";
import CalendarConnect from "../components/calendar/CalendarConnect";
import ProcessingSettings from "../components/ProcessingSettings";
import RememberedVoices from "../components/RememberedVoices";
import { KeyIcon, MicIcon, SpeakerIcon } from "../components/Icons";
import { commands } from "../lib/ipc";
import { useSettings } from "../lib/useSettings";
import { useCredentials } from "../lib/useCredentials";
import { useCalendar } from "../lib/useCalendar";
import { useTheme } from "../lib/useTheme";

// One settings row: thin alias over the shared Row primitive.
function SRow(props: { title: string; desc: string; control: ReactNode; icon?: ReactNode }) {
  return <Row {...props} />;
}

const idx = (arr: string[], v: string) => Math.max(0, arr.indexOf(v));

export default function Settings() {
  const { values, set } = useSettings();
  const creds = useCredentials();
  const cal = useCalendar();
  const [wizard, setWizard] = useState<{ replaceIcsId?: string } | null>(null);
  const { theme, setTheme } = useTheme();

  return (
    <div className="animate-fade">
      <PageHeader title="Settings" />

      <SectionHead title="Processing" className="mt-0" />
      <ProcessingSettings
        fallback={values.cloud_fallback}
        onFallback={(v) => set("cloud_fallback", v)}
      />

      <SectionHead title="Transcription & notes" />
      <Card>
        <SRow
          title="Cloud analysis model"
          desc="In Cloud mode, writes your summary and action items with Sarvam AI. Glyph tidies the transcript first, then writes the notes."
          control={
            <Pill tone="off" dot={false}>Sarvam-105B</Pill>
          }
        />
        <SRow
          title="Language"
          desc="Auto works for Hindi, English and a mix of both. Transcripts and notes are in English; the words as spoken are kept alongside."
          control={
            <Seg
              options={["Auto", <span className="dev">हिं</span>, "EN"]}
              value={idx(["auto", "hi", "en"], values.language)}
              onChange={(i) => set("language", ["auto", "hi", "en"][i])}
            />
          }
        />
      </Card>

      <SectionHead title="Your API keys" />
      <div className="flex items-start gap-3 mb-4 text-small text-muted max-w-[620px]">
        <KeyIcon className="w-4 h-4 mt-[2px] text-faint shrink-0" />
        <p>
          Glyph uses your own accounts, so you pay the AI provider directly at their price, with no
          markup. Keys are locked in your Mac’s Keychain and only ever sent to that provider.
        </p>
      </div>
      <Credentials
        status={creds.status}
        available={creds.available}
        error={creds.error}
        onChanged={creds.refresh}
      />

      <SectionHead title="Calendars" />
      <Card>
        <CalendarSources
          sources={cal.sources}
          busy={cal.loading}
          onReconnectGoogle={cal.connect}
          onReplaceLink={(id) => setWizard({ replaceIcsId: id })}
          onRemove={cal.removeSource}
          onAdd={() => setWizard({})}
          onRetry={cal.refresh}
        />
      </Card>
      {cal.error && (
        <Banner tone="error" className="mt-3">
          {cal.error}
        </Banner>
      )}
      {wizard && (
        <CalendarConnect
          replaceIcsId={wizard.replaceIcsId}
          onClose={() => setWizard(null)}
          onConnected={cal.refresh}
        />
      )}

      <SectionHead title="Recording & privacy" />
      <Card>
        <SRow
          title="Auto-record meetings"
          desc="For calendar meetings with a video link. Ask first shows a small prompt when the meeting starts."
          control={
            <Seg
              options={["Ask first", "Auto all"]}
              value={idx(["ask", "auto"], values.auto_record)}
              onChange={(i) => set("auto_record", ["ask", "auto"][i])}
            />
          }
        />
        <SRow
          title="Detect when I join meetings"
          desc="Offer to record when a Zoom, Teams or browser call starts, even if it isn’t on your calendar. Nothing records until you say so."
          control={
            <Seg
              options={["Off", "On"]}
              value={idx(["off", "on"], values.detect_meetings)}
              onChange={(i) => {
                const v = ["off", "on"][i];
                set("detect_meetings", v);
                // Revert the optimistic write if the runtime refused, so the
                // stored setting can't diverge from the sidecar until relaunch.
                commands.detectSetEnabled(v === "on").catch((e) => {
                  console.error("detect_set_enabled failed", e);
                  set("detect_meetings", v === "on" ? "off" : "on");
                });
              }}
            />
          }
        />
        <SRow
          title="Audio retention"
          desc="Keep the audio, or delete it automatically once the transcript is ready."
          control={
            <Seg
              options={["Keep", "Delete after"]}
              value={idx(["keep", "delete"], values.audio_retention)}
              onChange={(i) => set("audio_retention", ["keep", "delete"][i])}
            />
          }
        />
        <SRow
          title="Recording disclosure"
          desc="Show a reminder to tell everyone the call is being recorded. Recommended for client calls."
          control={
            <Seg
              options={["Off", "On"]}
              value={idx(["off", "on"], values.auto_disclosure)}
              onChange={(i) => set("auto_disclosure", ["off", "on"][i])}
            />
          }
        />
        <SRow
          title="Permissions"
          desc="Glyph needs the microphone for your voice and system audio for the other people on a call. Accessibility is optional: it lets Glyph read who is speaking in Zoom and Teams. Change these in System Settings."
          control={
            <div className="flex gap-2">
              <Btn sm onClick={() => commands.openPrivacySettings("microphone")}>
                <MicIcon className="w-[13px] h-[13px]" /> Microphone
              </Btn>
              <Btn sm onClick={() => commands.openPrivacySettings("screen")}>
                <SpeakerIcon className="w-[13px] h-[13px]" /> System audio
              </Btn>
              <Btn sm onClick={() => commands.openPrivacySettings("accessibility")}>
                Accessibility
              </Btn>
            </div>
          }
        />
      </Card>
      <SectionHead title="Voices" />
      <Card>
        <SRow
          title="Remember voices"
          desc="After you name a speaker once, recognise their voice in later recordings and name them automatically. Voice prints stay on this Mac."
          control={
            <Seg
              options={["Off", "On"]}
              value={idx(["off", "on"], values.voice_memory)}
              onChange={(i) => set("voice_memory", ["off", "on"][i])}
            />
          }
        />
        <RememberedVoices />
      </Card>
      <SectionHead title="Appearance" />
      <Card>
        <SRow
          title="Theme"
          desc="Follow your Mac, or choose light or dark."
          control={
            <Seg
              options={["Light", "Dark", "System"]}
              value={idx(["light", "dark", "system"], theme)}
              onChange={(i) => setTheme(["light", "dark", "system"][i] as typeof theme)}
            />
          }
        />
      </Card>

    </div>
  );
}
