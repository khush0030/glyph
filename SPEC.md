# SPEC.md — Glyph Technical Specification

> Desktop-first macOS meeting notetaker. Mic + system audio → local Whisper (Hindi/English/Hinglish) → OpenAI GPT-4o structured notes (proofread, then summarize). Calendar-driven + manual recording. Notes → PDF / Gmail. Minimal.

---

## 1. Goals & non-goals
**Goals (v1, cloud)**
- Manual **"Start recording"** for in-person / ad-hoc meetings (mic-first, system audio if present).
- Calendar-driven recording: show upcoming meetings, detect video links, auto- or ask-to-record at start time.
- Capture mic + system audio with no meeting bot and no virtual-audio-device install.
- Live transcript while recording; Hindi / English / Hinglish, auto-detected. Transcripts and notes are always English; the original speech text is kept per segment.
- Fold transcript + scratch notes into Summary / Key points / Decisions / Action items via OpenAI GPT-4o.
- **Add action items and notes manually** (with no recording) — quick-capture "anything on your mind", editable AI output, and blank "New note".
- A dedicated **Calendar** page listing all upcoming meetings (grouped by day) and a **Notes** library of past meetings.
- Everything stored locally (SQLite).

**Non-goals (v1)** — Windows/Linux, mobile, cloud sync, multi-user.

---

## 2. Target & constraints
- macOS **14.4+ (Sonoma)**, Apple Silicon. (Core Audio process tap needs 14.4+.)
- Chrome/native meeting apps both fine — desktop capture is OS-level, not browser-bound.
- 16 GB RAM assumed (local models are picked by RAM, §12).

---

## 3. Architecture
```
┌────────────────────────────────────────────────────────────┐
│ React + TS + Tailwind (Tauri WebView)                        │
│  Dashboard · Meeting/record · Settings                       │
│  depends only on 5 interfaces (AudioSource, Transcriber,     │
│  NoteGenerator, NotesStore, CalendarSource)                  │
└───────▲───────────────────────────────────┬─────────────────┘
 events │ (transcript, level, status)        │ commands
┌───────┴───────────────────────────────────▼─────────────────┐
│ Tauri Core (Rust)                                            │
│  AudioController · whisper.cpp · OpenAI client               │
│  Google Calendar client · SQLite · Keychain                  │
└───┬────────────────┬───────────────┬───────────────┬─────────┘
PCM │           WS   │          HTTPS │          HTTPS│
┌───▼────────┐ ┌─────▼──────┐ ┌───────▼──────┐ ┌──────▼───────┐
│ audiocap   │ │ whisper.cpp│ │ OpenAI        │ │ Google Cal / │
│ (Swift)    │ │ (local)    │ │ GPT-4o        │ │ Gmail APIs   │
└────────────┘ └────────────┘ └──────────────┘ └──────────────┘
```
All credentials in the macOS Keychain. No web backend.

**Recording flow:** trigger (manual button OR calendar start time) → `audiocap` streams 16 kHz PCM → Rust → saved WAV. On **Stop**, local Whisper transcribes → transcript + scratch → OpenAI (proofread, then summarize) → markdown notes. Action items are parsed into structured rows shown in the app.

---

## 4. Repo structure
```
glyph/
├─ CLAUDE.md · SPEC.md · ROADMAP.md
├─ design/ { mockup.html, glyph-logo.svg }
├─ sidecar/audiocap/         # Swift CLI: tap + mic + mix + resample → stdout
├─ src-tauri/
│  ├─ tauri.conf.json        # externalBin=audiocap, entitlements, plist
│  └─ src/
│     ├─ audio/  stt/  notes/  store/  calendar/  keychain.rs
│     ├─ commands.rs  events.rs  main.rs
└─ src/
   ├─ core/ { AudioSource, Transcriber, NoteGenerator, NotesStore, CalendarSource }.ts
   ├─ screens/ { Dashboard, Calendar, Notes, Meeting, Settings }.tsx
   ├─ components/ { Sidebar, RecordButton, Transcript, NotesView, ActionItems, AddActionItem, MeetingCard, CalendarList, NotesList, Toggles }
   └─ lib/ { ipc.ts, prompt.ts }
```

---

## 5. Audio capture (v1 spike)
Swift CLI `audiocap`. References: `insidegui/AudioCap`, `AudioTee`.
- System audio: default output → `CATapDescription` (mono global, exclude self) → `AudioHardwareCreateProcessTap` → private aggregate device (`kAudioAggregateDeviceTapListKey`, `kAudioAggregateDeviceIsPrivateKey=true`) → `AudioDeviceCreateIOProcIDWithBlock`.
- Mic: `AVAudioEngine` input tap (independent stream).
- Mix mic + system, resample to **16 kHz mono Int16** (`AVAudioConverter`), light input-gain guard.
- Output: length-framed PCM on stdout (`[u32 LE len][Int16 LE]`, ~100 ms frames); status/logs as JSON on stderr.
- **Manual mode** = mic only by default (no system audio needed for in-person); system audio added automatically if a tap is active.
- Permissions: mic (`NSMicrophoneUsageDescription` + AVCaptureDevice) and system-audio TCC prompt (handle silent-tap denial → settings deep-link).

## 6. Transcription — Scribe v2 (cloud default)
- Rust opens a WebSocket to Scribe v2 Realtime, key from Keychain. Send 16 kHz PCM, receive partial + final segments with word timestamps.
- **Source language = auto.** Output `Segment { text, lang, startMs, endMs, isFinal, originalText? }`: `text` is always English, `originalText` keeps the words as spoken (stored in `segments.original_text`).
- Behind `Transcriber` so local Whisper (the default engine, §12) and Sarvam share one interface.
- Set the ElevenLabs account to its strictest available retention.

## 7. Analysis — OpenAI GPT-4o (cloud default)
- Rust calls the OpenAI Chat Completions API, model `gpt-4o-mini` (default), key from Keychain. Implemented in `notes/mod.rs`.
- **Transcript cleanup (deterministic, `src-tauri/src/transcript/`):** every Transcriber's segments (local and cloud) go through `clean_segments` (and note generation re-runs `clean_text`): in-line and cross-line hallucination loops collapsed, live-partial duplicates dropped, stray Cyrillic/CJK tokens removed, silence hallucinations ("Thank you." over 30 s, "foreign") dropped, same-speaker fragments merged (their `original_text` joined), speakers renumbered by first appearance. Words and script are never changed; `original_text` is carried through untouched.
- **Two passes (`notes/pipeline.rs`, engine-agnostic via `notes/llm.rs::ChatBackend`):** (1) proofread in ~3.5k-char chunks into clean English (any leftover Hindi rendered with negation and who-does-what kept), each validated (same line count, plausible length, Latin script) and replaced by the deterministic text if it fails; meetings over ~40k chars are condensed per chunk into a digest; the local engine skips pass 1 above ~12k chars (local proofreading is slow and Whisper's translate pass already gives English); (2) summarize into strict JSON (forced tool call on Sarvam, schema-constrained `format` on Ollama, with one ungrammared retry if Ollama returns all-empty fields), validated (generic summary, not English, missing scratch lines, bad JSON, plus a model check for flipped negations, wrong person, or question written as decision) with one retry carrying the problems, then repaired (owners must be named in the transcript/scratch, no team/placeholder owners, cross-section dedupe).
- **Engines:** `engine = local` (default; `OllamaNative` with the Settings / RAM-recommended model, one `num_ctx` per meeting, reusing an already-loaded context) or `cloud` (`OpenAiCompat::sarvam`). `cloud_fallback = on` retries a failed local run on Sarvam when a key exists.
- **Output contract:** `{ summary, key_points, decisions, open_questions, action_items[] }`. **Each action item is structured** — `{ text, assignee?, dueHint? }`. **Transcripts and notes are always English; the original speech text is kept** in `segments.original_text` (CLAUDE.md rule #2). Names, places and terms stay as said; a Hindi term may appear in quotes with a short English gloss. Negated lines from the transcript are passed to the model so they stay negative. Every scratch line must appear in the notes. Eval: `notes/eval.rs` (`cargo test --release eval_notes_quality -- --ignored`).
- Well under 1¢/meeting on `gpt-4o-mini`. Offer `gpt-4o` ("deep notes") toggle for long, messy calls.

## 8. Calendar (`CalendarSource`)
Three sources, any mix, aggregated and de-duplicated (`src-tauri/src/calendar/`):
- **Mac Calendar** (`apple.rs`, EventKit in-process, recommended default): one TCC prompt (`NSCalendarsFullAccessUsageDescription` + `com.apple.security.personal-information.calendars`), reads whatever Calendar.app syncs (Google, Exchange, iCloud). Skips subscription/birthday calendars.
- **Calendar link** (`ics.rs`): secret iCal/ICS address from Google / Outlook / iCloud, stored in Keychain (`calendar_sources`). Read-only, no OAuth, no weekly expiry. Parser handles TZID (IANA, Windows names, VTIMEZONE offset), RRULE/EXDATE/RECURRENCE-ID.
- **Google account** (`google.rs`): OAuth (PKCE, system browser, loopback redirect) with the user's own OAuth client, entered via the in-app setup guide; tokens in Keychain. Also powers Gmail sending.
- Each source has its own status (`ok` / `needs_reconnect` / `error`) with a plain-English message (`error.rs`); one broken source never hides the others. `invalid_grant` maps to "needs reconnect".
- Poll events for the next window; parse `conferenceData` / location / description for Meet / Zoom / Teams links.
- Surface "upcoming meetings" on the Dashboard with per-meeting auto-record setting (Ask / Auto).
- At an event's start time: if it has a video link, fire the recording trigger per the user's setting (ask-first default). Enhancement: only prompt if the mic is actually in use by a meeting app.
- Join detection: `audiocap --detect` (mic-busy flag + process scan, no audio) fires the same ask-first prompt for calls not on the calendar; see `docs/superpowers/specs/2026-08-26-meeting-join-popup-design.md`.

## 9. Tasks — (removed)
- Asana action-item export was removed on 2026-08-26. Action items live in-app and in PDF / Gmail exports only.

## 10. IPC contract (frontend ↔ Rust)
**Commands:** `start_recording {source: manual|calendar, eventId?}` → sessionId; `stop_recording` → noteId; `list_notes`; `get_note {id}`; `update_title`; `save_scratch`; `regenerate_notes {id, model}`; `delete_note`; `delete_audio`; `get_settings`/`set_settings`; `check_permissions`/`open_permission_settings`; `calendar_connect`/`calendar_upcoming`, `calendar_sources`, `calendar_apple_enable`, `calendar_add_ics`/`calendar_update_ics`, `calendar_remove_source`, `calendar_cancel_connect`, `calendar_open_url`, `calendar_open_privacy`.
**Events:** `transcript://partial`, `transcript://final`, `recording://level`, `recording://status`, `notes://generated`, `meeting://detected {PromptPayload}` (→ prompt window), `meeting://ended` (→ prompt window), `prompt://record {PromptPayload}` (→ main window). Calendar ask-first now shows the same prompt window (via `show_prompt`) rather than a dedicated auto-record event; the earlier `meeting://starting` event is superseded.
**Prompt window commands:** `show_prompt {payload}` → shown?, `prompt_current`, `prompt_dismiss`, `prompt_timeout`, `prompt_record {payload}`, `detect_set_enabled {enabled}`.

## 11. Data model (SQLite)
```sql
notes(id, title, created_at, updated_at, source, lang_mode, engine, duration_sec, status, scratch, audio_path);
segments(id, note_id, idx, start_ms, end_ms, text, lang);
generated_notes(note_id, markdown, model, generated_at);
action_items(id, note_id, text, assignee, due_hint, source);   -- source: ai|manual
calendar_events(id, note_id, provider_event_id, title, start_ts, link, auto_record);
settings(key, value);
```

## 12. Local processing (the DEFAULT engine since Dec 2026)
Same interfaces, local implementations: `Transcriber` → whisper.cpp (whisper-rs, Metal, large-v3 5-bit `q5_0` by default, full precision optional), two passes per recording: translate task → English `text`, transcribe task → `original_text`, joined by time. `NoteGenerator` → Ollama with the same prompts and schema as cloud (JSON-schema structured output), model by RAM: `qwen3:30b-a3b` ≥32 GB, `qwen3:8b` ≥16 GB, `qwen3:4b` below. Settings has one Local / Cloud switch (`get_engine` / `set_engine`, event `engine://changed`), readiness checks (Ollama installed / running, models downloaded, Sarvam key) with a one-click fix for each, model downloads with progress (`local://download`), and an optional cloud fallback (off by default). Code: `src-tauri/src/local/`, `whisper/`, `notes/`.

## 13. Open decisions — resolve before the dependent milestone
1. ~~Calendar = Google OAuth vs EventKit~~ Resolved 2026-12-04: EventKit (default) + ICS links + optional Google OAuth (see §8).
2. **Auto-record default = Ask first** (recommended) vs Auto-record all. Confirm; affects M5.
3. **Devanagari** output (recommended) vs romanized Hindi. Confirm; affects M3 prompt.
4. **Distribution** — personal Mac (self-sign) vs notarized build. Affects M9.

## 14. References
- `insidegui/AudioCap`, `AudioTee` (Core Audio tap, macOS 14.4+).
- ElevenLabs Scribe v2 Realtime WebSocket API.
- OpenAI Chat Completions API, `gpt-4o-mini` / `gpt-4o`.
- Google Calendar API (OAuth PKCE, `conferenceData`).
