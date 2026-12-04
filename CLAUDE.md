# CLAUDE.md — Glyph

Read this first, every session. `SPEC.md` is the detail, `ROADMAP.md` is the order of work. Ship the cloud path first; local "Private Mode" comes later as its own milestone.

## What we're building
**Glyph** — a desktop-first macOS meeting notetaker. It records mic + system audio (online calls) or mic alone (in-person meetings), transcribes Hindi / English / Hinglish, and turns the transcript plus the user's sparse typed notes into clean structured notes (summary, key points, decisions, action items). It pulls upcoming meetings from the calendar and can auto- or manually start recording. Granola-style, clean, minimal.

## Locked stack (do not change without asking)
- **Shell:** Tauri v2 — Rust core + React + TypeScript + Tailwind frontend.
- **Audio capture:** native **Swift CLI sidecar** — Core Audio process tap (system audio) + AVAudioEngine (mic), mixed to 16 kHz mono PCM, streamed to Rust over stdout. Shipped as a Tauri `externalBin`.
- **STT (cloud default):** **Sarvam AI Saaras (`saaras:v3`) batch STT** — transcribe-after-stop: the WAV is uploaded as a one-file batch job (up to 2 h), polled, output mapped to segments with speaker diarization labels. `language_code = unknown` (auto), `mode = transcribe`. (Replaced ElevenLabs Scribe on 2026-08-26 — Sarvam credits + better Hindi/Hinglish.)
- **Analysis LLM (cloud default):** **Sarvam AI `sarvam-105b`** via its OpenAI-compatible `/v1/chat/completions` (tools + forced tool_choice supported), two-pass: proofread the transcript, then summarize. One Sarvam key (`sarvam_api_key` in Keychain) serves both STT and LLM. (Haiku → GPT-4o-mini on 2026-06-27, → Sarvam on 2026-08-26.)
- **Private Mode (local, later milestone):** Whisper large-v3-turbo (`whisper.cpp`/whisper-rs, Metal) + Ollama (`qwen2.5:7b`). Same interfaces — a toggle, not a second app.
- **Calendar:** Google Calendar API via OAuth (PKCE, system browser, token in macOS Keychain).
- **Storage:** local **SQLite**. No web backend — the desktop app holds API keys in the macOS Keychain and calls Sarvam / Google (Calendar + Gmail) directly.

## The five swappable interfaces (core rule)
The React UI depends ONLY on these, never on a concrete implementation. Cloud vs local is which implementation is wired in.
- `AudioSource` — emits 16 kHz mono PCM (+ RMS). Always the native sidecar.
- `Transcriber` — PCM → `{text, lang, startMs, endMs, isFinal}`. Cloud: Sarvam Saaras (batch). Local: Whisper.
- `NoteGenerator` — transcript + scratch → markdown. Cloud: Sarvam-105B (two-pass). Local: Ollama.
- `NotesStore` — SQLite persistence.
- `CalendarSource` — upcoming events + video-link detection. Google Calendar.

## Hard rules
1. **Keys live in the macOS Keychain only** — never in the repo, never in plaintext config. Sarvam/Google tokens all go through Keychain.
2. **Do not translate transcribed text.** Every line stays in the language spoken. The note-gen prompt enforces this. Translation is a future opt-in feature.
3. **Always run STT with language = multi / auto.** Never force `hi` or `en`.
4. **Spike the risky thing first.** The Swift audio sidecar is ~80% of the project risk. M1 proves it before any UI polish or note-gen.
5. **Two record triggers, one pipeline.** Manual ("Start recording" button) and calendar-driven (auto / ask-first) both feed the same capture → transcribe → notes flow. Build manual first; calendar is a later trigger on top.
6. **Recording is consent-sensitive.** Always show a visible recording indicator. Offer an optional auto-disclosure line in notes. These are real client calls.
7. **Minimal > clever.** React hooks for state, no Redux, no abstraction beyond the five interfaces. UI follows the **"Quiet paper" design system** (owner decision, Dec 2026; supersedes `design/mockup.html`): warm off-white paper / warm charcoal dark, Newsreader serif (bundled) for headings and the meeting document, macOS system sans for chrome, one restrained ink-indigo accent, recording red reserved for capture, brand lime only inside the logo mark. Tokens live in `src/index.css` + `tailwind.config.ts`; build new UI from the primitives in `src/components/ui.tsx` (Card, Row, Btn, Seg, Switch, Field, Modal, Banner, Empty, Skeleton, Pill, LevelMeter, RecDot…), never from raw hex colours or one-off class soups.

## Conventions
- Rust: `thiserror`, `tracing` (local file only), no `unwrap()` in non-test code.
- Frontend: TypeScript strict, Tailwind, functional components. Brand = `design/glyph-logo.svg` (rendered quietly via `BrandMark`); menu-bar template icons in `design/tray/`. Pages = Home, Calendar, Notes, Meeting, Settings, plus first-run Onboarding. UI work in a plain browser: `pnpm dev` installs a sample-data IPC mock (`src/dev/mockIpc.ts`, dev-only); screenshots live in `docs/screenshots/`.
- IPC: everything through the typed command/event contract in `SPEC.md §10`.
- OAuth: loopback + PKCE via the system browser; tokens to Keychain. No client secrets in the bundle.
- Commit one ROADMAP slice per commit with its acceptance criterion.

## When unsure
Stop and surface the decision — especially anything touching macOS audio APIs, signing/entitlements, putting a key outside the Keychain, or deviating from the five-interface structure. Resolve `SPEC.md §13` open items before the milestone that depends on them.
