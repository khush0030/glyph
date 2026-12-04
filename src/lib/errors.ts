import { invoke } from "@tauri-apps/api/core";

/** Send a frontend error to the Rust log file (~/Library/Logs/Glyph). Never
 *  throws; a no-op outside Tauri. */
export function logClientError(source: string, err: unknown): void {
  const message =
    err instanceof Error ? `${err.message}\n${err.stack ?? ""}` : String(err);
  try {
    invoke("log_client_error", { source, message }).catch(() => {});
  } catch {
    /* not in Tauri */
  }
  console.error(`[${source}]`, err);
}

/** Map a raw backend / JS error to a short sentence a user can act on. The raw
 *  text goes to the log via logClientError, never to the screen. */
export function friendlyError(err: unknown, action: "start" | "stop" | "transcribe" | "generic" = "generic"): string {
  const raw = (err instanceof Error ? err.message : String(err ?? "")).toLowerCase();
  if (raw.includes("already recording")) return "A recording is already running.";
  if (raw.includes("not recording")) return "There was no recording to stop.";
  if (raw.includes("permission") || raw.includes("not authorized") || raw.includes("denied"))
    return "Glyph needs microphone access. Check System Settings › Privacy & Security.";
  if (raw.includes("network") || raw.includes("timed out") || raw.includes("dns") || raw.includes("connect"))
    return "Couldn't reach the transcription service. Check your connection and try Re-transcribe.";
  if (raw.includes("api key") || raw.includes("401") || raw.includes("403") || raw.includes("unauthorized"))
    return "The transcription key was rejected. Check it in Settings.";
  if (raw.includes("no space") || raw.includes("disk"))
    return "Your disk is full, so the recording couldn't be saved.";
  switch (action) {
    case "start":
      return "Couldn't start recording. Try again; if it keeps failing, restart Glyph.";
    case "stop":
      return "Something went wrong while stopping. Your audio was kept.";
    case "transcribe":
      return "Transcription failed. Your audio is saved; try Re-transcribe.";
    default:
      return "Something went wrong. Please try again.";
  }
}
