import { useCallback, useEffect, useState } from "react";
import { commands } from "./ipc";

// App settings persisted in the SQLite `settings` table via get/set_settings.
export type SettingsMap = Record<string, string>;

export const DEFAULTS: SettingsMap = {
  engine: "local",
  cloud_fallback: "off",
  analysis_model: "sarvam-105b",
  notes_depth: "concise",
  language: "auto",
  stt_language: "auto",
  auto_record: "ask",
  detect_meetings: "on",
  audio_retention: "keep",
  auto_disclosure: "off",
  voice_memory: "on",
  theme: "system",
  onboarded: "no",
};

export function useSettings() {
  const [values, setValues] = useState<SettingsMap>(DEFAULTS);
  const [loaded, setLoaded] = useState(false);
  const [available, setAvailable] = useState(true);

  useEffect(() => {
    (async () => {
      try {
        const stored = await commands.getSettings();
        setValues({ ...DEFAULTS, ...stored });
      } catch {
        setAvailable(false);
      } finally {
        setLoaded(true);
      }
    })();
  }, []);

  const set = useCallback(
    async (key: string, value: string) => {
      setValues((v) => ({ ...v, [key]: value }));
      try {
        await commands.setSettings({ [key]: value });
      } catch {
        setAvailable(false);
      }
    },
    []
  );

  return { values, set, loaded, available };
}
