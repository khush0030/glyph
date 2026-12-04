import { useCallback, useEffect, useState } from "react";
import { Btn, Row } from "./ui";
import { commands, type VoiceInfo } from "../lib/ipc";

// Settings → "Remembered voices": people Glyph recognises by voice. Voices
// are stored on this Mac only; Forget removes one for good.
export default function RememberedVoices() {
  const [voices, setVoices] = useState<VoiceInfo[] | null>(null);
  const load = useCallback(() => {
    commands
      .listVoices()
      .then(setVoices)
      .catch(() => setVoices([]));
  }, []);
  useEffect(load, [load]);

  if (!voices) return null;
  if (voices.length === 0) {
    return (
      <Row
        title="Remembered voices"
        desc="None yet. Name a speaker in a transcript and Glyph will recognise their voice next time."
      />
    );
  }
  return (
    <>
      {voices.map((v) => (
        <Row
          key={v.name}
          title={v.name}
          desc={`Learned from ${v.samples} recording${v.samples === 1 ? "" : "s"}`}
          control={
            <Btn
              sm
              variant="quiet"
              onClick={() => commands.deleteVoice(v.name).then(load).catch(load)}
            >
              Forget
            </Btn>
          }
        />
      ))}
    </>
  );
}
