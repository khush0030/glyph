// Typed wrappers over the Tauri command/event contract (SPEC §10). M0 defines
// the surface; concrete commands are implemented per milestone. Importing the
// Tauri API lazily keeps the app runnable in a plain browser during UI work.
import { invoke } from "@tauri-apps/api/core";
import { listen, type EventCallback } from "@tauri-apps/api/event";

import type { RecordMode } from "../core/AudioSource";

export interface VoiceInfo {
  name: string;
  /** How many recordings this voice was learned from. */
  samples: number;
  updatedAt: number;
}

// ---- Commands (frontend → Rust) -------------------------------------------
export const commands = {
  startRecording: (source: RecordMode, eventId?: string) =>
    invoke<string>("start_recording", { source, eventId }),
  stopRecording: () => invoke<string>("stop_recording"),
  /** WAV path of a recording in progress (survives a webview reload), or null. */
  recordingActive: () => invoke<string | null>("recording_active"),
  // Transcribe a finished recording WAV → segments. engine: "local" (default,
  // whisper.cpp on this Mac) or "cloud" (Sarvam batch STT).
  // language: undefined/"auto" = auto-detect, or "hi"/"en" to force.
  // cloudFallback: if local fails and a Sarvam key exists, retry on cloud.
  transcribeRecording: (
    wavPath: string,
    language?: string,
    engine?: string,
    cloudFallback?: boolean
  ) =>
    invoke<StoredSegment[]>("transcribe_recording", { wavPath, language, engine, cloudFallback }),
  // NotesStore (SQLite persistence).
  createNote: (source: NoteSource, title?: string) =>
    invoke<string>("create_note", { source, title }),
  listNotes: () => invoke<NoteSummary[]>("list_notes"),
  getNote: (id: string) => invoke<NoteDetail>("get_note", { id }),
  updateTitle: (id: string, title: string) =>
    invoke<void>("update_title", { id, title }),
  saveScratch: (id: string, scratch: string) =>
    invoke<void>("save_scratch", { id, scratch }),
  saveSegments: (noteId: string, segments: StoredSegment[]) =>
    invoke<void>("save_segments", { noteId, segments }),
  saveGenerated: (noteId: string, note: GeneratedNote) =>
    invoke<void>("save_generated", {
      noteId,
      summary: note.summary,
      keyPoints: note.keyPoints,
      decisions: note.decisions,
      openQuestions: note.openQuestions,
      actionItems: note.actionItems,
      model: note.model,
      speakers: note.speakers ?? {},
    }),
  // Name or rename one speaker label ("Them", "Speaker 2"); "" restores the label.
  setSpeakerName: (noteId: string, label: string, name: string) =>
    invoke<void>("set_speaker_name", { noteId, label, name }),
  // Remembered voices (on-device speaker embeddings, one per named person).
  listVoices: () => invoke<VoiceInfo[]>("list_voices"),
  deleteVoice: (name: string) => invoke<void>("delete_voice", { name }),
  addActionItem: (noteId: string, text: string, assignee?: string, dueHint?: string) =>
    invoke<string>("add_action_item", { noteId, text, assignee, dueHint }),
  deleteActionItem: (id: string) => invoke<void>("delete_action_item", { id }),
  setRecordingResult: (id: string, audioPath: string | null, durationSec: number) =>
    invoke<void>("set_recording_result", { id, audioPath, durationSec }),
  deleteNote: (id: string) => invoke<void>("delete_note", { id }),
  restoreNote: (id: string) => invoke<void>("restore_note", { id }),
  listDeletedNotes: () => invoke<NoteSummary[]>("list_deleted_notes"),
  deleteAudio: (id: string) => invoke<void>("delete_audio", { id }),
  revealNoteFiles: (id: string) => invoke<string>("reveal_note_files", { id }),
  getSettings: () => invoke<Record<string, string>>("get_settings"),
  setSettings: (kv: Record<string, string>) => invoke("set_settings", { kv }),
  openPrivacySettings: (pane: "microphone" | "screen" | "accessibility") =>
    invoke<void>("open_privacy_settings", { pane }),
  checkPermissions: () => invoke<Permissions>("check_permissions"),
  requestPermissions: () => invoke<Permissions>("request_permissions"),
  /** Optional: Accessibility, for Zoom / Teams speaker names. */
  requestAccessibility: () => invoke<Permissions>("request_accessibility"),
  openPermissionSettings: () => invoke<void>("open_permission_settings"),

  // Calendar — any mix of Mac Calendar (EventKit), secret ICS addresses and
  // Google accounts (OAuth PKCE). Errors are already plain-English strings.
  calendarConnected: () => invoke<boolean>("calendar_connected"),
  calendarSources: () => invoke<CalendarSourceInfo[]>("calendar_sources"),
  calendarAppleAccess: () => invoke<AppleCalendarAccess>("calendar_apple_access"),
  calendarAppleEnable: () => invoke<AppleCalendarAccess>("calendar_apple_enable"),
  calendarOpenPrivacy: () => invoke<void>("calendar_open_privacy"),
  calendarAddIcs: (url: string, label?: string) =>
    invoke<CalendarSourceInfo>("calendar_add_ics", { url, label }),
  calendarUpdateIcs: (id: string, url: string) =>
    invoke<CalendarSourceInfo>("calendar_update_ics", { id, url }),
  calendarRemoveSource: (id: string) => invoke<void>("calendar_remove_source", { id }),
  calendarOpenUrl: (url: string) => invoke<void>("calendar_open_url", { url }),
  // Google sign-in in the browser; also the Reconnect action for a dead token.
  calendarConnect: () => invoke<void>("calendar_connect"),
  calendarCancelConnect: () => invoke<void>("calendar_cancel_connect"),
  // Omit email to disconnect every account; pass one to remove just that account.
  calendarDisconnect: (email?: string) =>
    invoke<void>("calendar_disconnect", { email }),
  calendarAccounts: () => invoke<string[]>("calendar_accounts"),
  calendarUpcoming: () => invoke<CalendarEvent[]>("calendar_upcoming"),
  // Best-effort attendee emails for a finished meeting, matched by title across
  // recent + upcoming calendar events. Empty if not connected or no match.
  calendarAttendees: (title: string) =>
    invoke<string[]>("calendar_attendees", { title }),

  // Export / share — build the PDF in the webview, hand the bytes to Rust.
  saveNotePdf: (noteId: string, pdfBase64: string) =>
    invoke<string>("save_note_pdf", { noteId, pdfBase64 }),
  gmailSend: (
    from: string,
    to: string[],
    subject: string,
    body: string,
    pdfBase64: string,
    filename: string
  ) => invoke<void>("gmail_send", { from, to, subject, body, pdfBase64, filename }),

  // Notes — fold transcript + scratch into structured notes. engine "local"
  // (default) = Ollama on this Mac; "cloud" = Sarvam AI.
  generateNotes: (
    transcript: string,
    scratch: string,
    model?: AnalysisModelId,
    depth?: NotesDepth,
    engine?: string,
    cloudFallback?: boolean,
    noteId?: string
  ) =>
    invoke<GeneratedNote>("generate_notes", {
      noteId,
      transcript,
      scratch,
      model,
      depth,
      engine,
      cloudFallback,
    }),

  // Processing engine (Local default / Cloud). getEngine/setEngine are the
  // single source of truth, also for the menu bar; setEngine broadcasts
  // EVENTS.engineChanged.
  getEngine: () => invoke<Engine>("get_engine"),
  setEngine: (engine: Engine) => invoke<Engine>("set_engine", { engine }),
  engineReadiness: (engine?: Engine) => invoke<Readiness>("engine_readiness", { engine }),
  localStatus: () => invoke<LocalStatus>("local_status"),
  // Progress arrives on EVENTS.localDownload.
  downloadWhisperModel: (id: string) => invoke<void>("download_whisper_model", { id }),
  pullLlmModel: (tag: string) => invoke<void>("pull_llm_model", { tag }),
  // Opens the Ollama app if installed; resolves true once it answers.
  startOllama: () => invoke<boolean>("start_ollama"),
  openOllamaDownload: () => invoke<void>("open_ollama_download"),

  // Credentials — secrets go to the Keychain; status returns booleans only.
  setCredential: (id: CredentialId, value: string) =>
    invoke<void>("set_credential", { id, value }),
  deleteCredential: (id: CredentialId) =>
    invoke<void>("delete_credential", { id }),
  credentialStatus: () =>
    invoke<CredentialStatus[]>("credential_status"),

  // Prompt window (floating popup) — one surface for calendar + join triggers.
  // Resolves false when the prompt was suppressed (recording / popup up /
  // dismiss cooldown) so the caller can retry.
  showPrompt: (payload: PromptPayload) => invoke<boolean>("show_prompt", { payload }),
  promptCurrent: () => invoke<PromptPayload | null>("prompt_current"),
  promptDismiss: () => invoke<void>("prompt_dismiss"),
  // Auto-hide after 60 s — hides without starting the Dismiss cooldown.
  promptTimeout: () => invoke<void>("prompt_timeout"),
  promptRecord: (payload: PromptPayload) => invoke<void>("prompt_record", { payload }),
  // Join detection on/off (persist the setting separately via setSettings).
  detectSetEnabled: (enabled: boolean) => invoke<void>("detect_set_enabled", { enabled }),

  // Menu-bar item: push what it should show (recording, elapsed, next meeting, engine).
  trayUpdate: (status: TrayStatus) => invoke<void>("tray_update", { status }),
};

export interface TrayStatus {
  recording: boolean;
  transcribing: boolean;
  elapsedSec: number;
  nextTitle: string | null;
  nextTime: string | null;
  /** "local" or "cloud" (from get_engine). */
  engine: string;
}

/** Menu-bar click forwarded to the main window. */
export interface TrayAction {
  action: "toggle-record" | "open" | "settings" | "engine";
  value: string | null;
}

export interface CalendarEvent {
  id: string;
  title: string;
  startTs: number; // epoch ms
  endTs: number;
  link: string | null;
  platform: string | null;
  attendees: string[];
  attendeeEmails: string[];
  account: string;
  autoRecord: string;
}

export type CalendarSourceKind = "apple" | "ics" | "google";
export type CalendarSourceState = "unknown" | "ok" | "needs_reconnect" | "error";
export interface CalendarSourceInfo {
  id: string;
  kind: CalendarSourceKind;
  label: string;
  state: CalendarSourceState;
  /** Plain-English problem + fix when state isn't ok. */
  message: string | null;
  lastSyncMs: number | null;
  eventCount: number | null;
}
export type AppleCalendarAccess =
  | "not_determined"
  | "granted"
  | "denied"
  | "restricted"
  | "unsupported";

/** What the floating prompt shows. kind: "starting" = calendar start time,
 *  "detected" = a call was joined. */
export interface PromptPayload {
  kind: "starting" | "detected";
  title: string;
  platform: string | null;
  startTs: number | null; // epoch ms; null for ad-hoc calls
  attendees: string[];
  eventId: string | null;
}

export type MicPermission = "authorized" | "denied" | "restricted" | "undetermined";
export type ScreenPermission = "granted" | "denied";
export interface Permissions {
  mic: MicPermission;
  screen: ScreenPermission;
  /** Optional; only Zoom / Teams desktop speaker names need it. */
  accessibility: ScreenPermission;
}

export type AnalysisModelId = "sarvam-105b";
export type NotesDepth = "concise" | "detailed";

export interface GeneratedActionItem {
  text: string;
  assignee?: string;
  dueHint?: string;
}

export interface GeneratedNote {
  summary: string;
  keyPoints: string[];
  decisions: string[];
  openQuestions: string[];
  actionItems: GeneratedActionItem[];
  model: string;
  /** Speaker label → real name, when known. */
  speakers?: Record<string, string>;
}

export type NoteSource = "recorded" | "manual" | "calendar";

export interface NoteSummary {
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  source: NoteSource;
  status: string;
  actionItemCount: number;
}

export interface StoredSegment {
  text: string;
  lang: string;
  startMs: number;
  endMs: number;
  /** Words as spoken (e.g. Hindi in Devanagari) when `text` is the English translation. */
  originalText?: string;
}

export interface StoredActionItem {
  id: string;
  text: string;
  assignee?: string;
  dueHint?: string;
  source: "ai" | "manual";
}

export interface NoteDetail {
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  source: NoteSource;
  status: string;
  scratch: string;
  durationSec: number;
  audioPath: string | null;
  segments: StoredSegment[];
  generated: {
    summary: string;
    keyPoints: string[];
    decisions: string[];
    openQuestions: string[];
    model: string;
    speakers?: Record<string, string>;
  } | null;
  actionItems: StoredActionItem[];
}

export type CredentialId =
  | "sarvam_api_key"
  | "google_oauth_client_id"
  | "google_oauth_client_secret";

export interface CredentialStatus {
  id: CredentialId;
  present: boolean;
}

// ---- Events (Rust → frontend) ---------------------------------------------
export const EVENTS = {
  transcriptPartial: "transcript://partial",
  transcriptFinal: "transcript://final",
  recordingLevel: "recording://level",
  recordingStatus: "recording://status",
  notesGenerated: "notes://generated",
  meetingDetected: "meeting://detected",
  meetingEnded: "meeting://ended",
  promptRecord: "prompt://record",
  localDownload: "local://download",
  engineChanged: "engine://changed",
  trayAction: "tray://action",
} as const;

export type Engine = "local" | "cloud";

export interface ReadinessIssue {
  /** ollama_missing | ollama_stopped | llm_missing | whisper_missing | sarvam_key_missing */
  code: string;
  message: string;
}

export interface Readiness {
  engine: Engine;
  ready: boolean;
  /** One plain line on where the data goes. */
  summary: string;
  issues: ReadinessIssue[];
}

export interface ModelOption {
  id: string;
  label: string;
  sizeMb: number;
  installed: boolean;
  recommended: boolean;
  selected: boolean;
}

export interface LocalStatus {
  ramGb: number;
  engine: Engine;
  whisperModels: ModelOption[];
  llmModels: ModelOption[];
  ollamaInstalled: boolean;
  ollamaRunning: boolean;
  cloudKey: boolean;
  local: Readiness;
  cloud: Readiness;
}

export interface DownloadProgress {
  kind: "whisper" | "llm";
  id: string;
  pct: number;
  done: boolean;
  error?: string;
}

export function on<T>(
  event: (typeof EVENTS)[keyof typeof EVENTS],
  cb: EventCallback<T>
) {
  return listen<T>(event, cb);
}
