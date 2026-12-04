import type { ReactNode } from "react";
import PageHeader from "../components/PageHeader";
import { Card, SectionHead, Seg, Row, Btn, Pill } from "../components/ui";
import Credentials from "../components/Credentials";
import { CalendarIcon, KeyIcon, MicIcon, SpeakerIcon } from "../components/Icons";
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
  const { theme, setTheme } = useTheme();

  return (
    <div className="animate-fade">
      <PageHeader title="Settings" />

      <SectionHead title="Transcription & notes" className="mt-0" />
      <Card>
        <SRow
          title="Transcription engine"
          desc="Cloud sends the audio to Sarvam AI for the most accurate Hindi, English and Hinglish. Private keeps everything on this Mac, a little slower."
          control={
            <Seg
              options={["Cloud", "Private"]}
              value={idx(["cloud", "private"], values.engine)}
              onChange={(i) => set("engine", ["cloud", "private"][i])}
            />
          }
        />
        <SRow
          title="Analysis model"
          desc="Writes your summary and action items. Glyph tidies the transcript first, then writes the notes."
          control={
            <Pill tone="off" dot={false}>Sarvam-105B</Pill>
          }
        />
        <SRow
          title="Language"
          desc="Auto works for Hindi, English and a mix of both. Words always stay in the language they were spoken."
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

      <SectionHead title="Calendar & email" />
      <Card>
        <SRow
          icon={<CalendarIcon className="w-[18px] h-[18px]" />}
          title="Google accounts"
          desc="See upcoming meetings from one or more Google accounts and email notes from Gmail. Glyph only reads your calendar."
          control={
            !creds.isSet("google_oauth_client_id") ? (
              <span className="text-small text-faint">Add the Google keys above first</span>
            ) : (
              <div className="flex flex-col items-end gap-[6px] min-w-[220px]">
                {cal.accounts.map((email) => (
                  <span
                    key={email}
                    className="inline-flex items-center gap-[8px] text-[12px] bg-green-soft text-green rounded-full pl-[10px] pr-[7px] py-[3px]"
                  >
                    <span className="w-[5px] h-[5px] rounded-full bg-green" />
                    {email}
                    <button
                      type="button"
                      onClick={() => cal.disconnect(email)}
                      className="text-green/70 hover:text-green text-[14px] leading-none"
                      aria-label={`Disconnect ${email}`}
                    >
                      ×
                    </button>
                  </span>
                ))}
                <Btn sm onClick={() => cal.connect()} disabled={cal.loading}>
                  {cal.loading ? "Waiting for Google…" : cal.accounts.length ? "Add another account" : "Connect Google"}
                </Btn>
              </div>
            )
          }
        />
      </Card>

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
          desc="Glyph needs the microphone for your voice and system audio for the other people on a call. Change these in System Settings."
          control={
            <div className="flex gap-2">
              <Btn sm onClick={() => commands.openPrivacySettings("microphone")}>
                <MicIcon className="w-[13px] h-[13px]" /> Microphone
              </Btn>
              <Btn sm onClick={() => commands.openPrivacySettings("screen")}>
                <SpeakerIcon className="w-[13px] h-[13px]" /> System audio
              </Btn>
            </div>
          }
        />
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
