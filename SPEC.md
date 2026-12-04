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

**Non-goals (v1)** — local transcription/LLM (that's Private Mode, §12), Windows/Linux, mobile, cloud sync, multi-user.

---

## 2. Target & constraints
- macOS **14.4+ (Sonoma)**, Apple Silicon. (Core Audio process tap needs 14.4+.)
- Chrome/native meeting apps both fine — desktop capture is OS-level, not browser-bound.
- 16 GB RAM assumed (matters mainly for Private Mode later).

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
- Behind `Transcriber` so local Whisper drops in later (Private Mode).
- Set the ElevenLabs account to its strictest available retention.

## 7. Analysis — OpenAI GPT-4o (cloud default)
- Rust calls the OpenAI Chat Completions API, model `gpt-4o-mini` (default), key from Keychain. Implemented in `notes/mod.rs`.
- **Two passes:** (1) proofread the raw transcript — fix STT errors, grammar, filler; same language, no summary, no translation; (2) summarize the cleaned transcript into structured notes via a forced `emit_notes` function call.
- **Output contract:** `{ summary, key_points, decisions, open_questions, action_items[] }`. **Each action item is structured** — `{ text, assignee?, dueHint? }`. Notes are written in **English** (Hindi/Hinglish translated for the notes); the transcript is English, with the words as spoken preserved in `original_text`. Treat scratch notes as high-priority. Terse, no preamble.
- Well under 1¢/meeting on `gpt-4o-mini`. Offer `gpt-4o` ("deep notes") toggle for long, messy calls.

## 8. Calendar — Google Calendar (`CalendarSource`)
- OAuth (PKCE, system browser, loopback redirect), token in Keychain. Scope: read-only calendar events.
- Poll events for the next window; parse `conferenceData` / location / description for Meet / Zoom / Teams links.
- Surface "upcoming meetings" on the Dashboard with per-meeting auto-record setting (Ask / Auto).
- At an event's start time: if it has a video link, fire the recording trigger per the user's setting (ask-first default). Enhancement: only prompt if the mic is actually in use by a meeting app.
- Join detection: `audiocap --detect` (mic-busy flag + process scan, no audio) fires the same ask-first prompt for calls not on the calendar; see `docs/superpowers/specs/2026-08-26-meeting-join-popup-design.md`.

## 9. Tasks — (removed)
- Asana action-item export was removed on 2026-08-26. Action items live in-app and in PDF / Gmail exports only.

## 10. IPC contract (frontend ↔ Rust)
**Commands:** `start_recording {source: manual|calendar, eventId?}` → sessionId; `stop_recording` → noteId; `list_notes`; `get_note {id}`; `update_title`; `save_scratch`; `regenerate_notes {id, model}`; `delete_note`; `delete_audio`; `get_settings`/`set_settings`; `check_permissions`/`open_permission_settings`; `calendar_connect`/`calendar_upcoming`.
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
1. **Calendar = Google OAuth** (recommended) vs EventKit. Confirm; blocks M5.
2. **Auto-record default = Ask first** (recommended) vs Auto-record all. Confirm; affects M5.
3. **Devanagari** output (recommended) vs romanized Hindi. Confirm; affects M3 prompt.
4. **Distribution** — personal Mac (self-sign) vs notarized build. Affects M9.

## 14. References
- `insidegui/AudioCap`, `AudioTee` (Core Audio tap, macOS 14.4+).
- ElevenLabs Scribe v2 Realtime WebSocket API.
- OpenAI Chat Completions API, `gpt-4o-mini` / `gpt-4o`.
- Google Calendar API (OAuth PKCE, `conferenceData`).
