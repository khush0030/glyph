// Dev-browser-only IPC mock. Loaded by main.tsx ONLY when running under plain
// `pnpm dev` in a browser (no Tauri runtime), so screens render with sample
// data for UI work and screenshots. Never bundled into the Tauri app path.
//
// URL flags: ?onboard=1 (first-run flow), ?prompt=1 (floating prompt window),
// ?empty=1 (no notes / no calendar), ?theme=dark|light.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";

const q = new URLSearchParams(location.search);
const empty = q.has("empty");
const now = Date.now();
const H = 3600_000;
const at = (h: number, m = 0) => {
  const d = new Date();
  d.setHours(h, m, 0, 0);
  return d.getTime();
};

const settings: Record<string, string> = {
  onboarded: q.has("onboard") ? "no" : "yes",
  theme: q.get("theme") ?? "light",
  auto_disclosure: "on",
};

const events = [
  { id: "e1", title: "Weekly sync with Ryan & Co", startTs: at(15, 30), endTs: at(16), link: "https://meet.google.com/x", platform: "Google Meet", attendees: ["Matt Ryan", "Vineet Patel"], attendeeEmails: ["matt@ryanco.com"], account: "khush@oltaflock.ai", autoRecord: "ask" },
  { id: "e2", title: "Boland Travel pilot review", startTs: at(17), endTs: at(17, 45), link: "https://zoom.us/j/1", platform: "Zoom", attendees: ["Marianne", "Suzanne"], attendeeEmails: [], account: "khush@oltaflock.ai", autoRecord: "auto" },
  { id: "e3", title: "Design crit: Glyph onboarding", startTs: at(11) + 24 * H, endTs: at(11, 30) + 24 * H, link: null, platform: null, attendees: ["Vidhi"], attendeeEmails: [], account: "khush@oltaflock.ai", autoRecord: "ask" },
];

const notes = [
  { id: "n1", title: "Pricing call with Travluxe", createdAt: now - 2 * H, updatedAt: now - 2 * H, source: "recorded", status: "done", actionItemCount: 3 },
  { id: "n2", title: "Hiring sync: engineering intern", createdAt: now - 5 * H, updatedAt: now - 5 * H, source: "calendar", status: "done", actionItemCount: 1 },
  { id: "n3", title: "Ideas for the menu bar", createdAt: now - 26 * H, updatedAt: now - 26 * H, source: "manual", status: "done", actionItemCount: 0 },
  { id: "n4", title: "Boland Travel kickoff", createdAt: now - 50 * H, updatedAt: now - 50 * H, source: "recorded", status: "done", actionItemCount: 4 },
  { id: "n5", title: "Quarterly planning", createdAt: now - 74 * H, updatedAt: now - 74 * H, source: "calendar", status: "done", actionItemCount: 2 },
];

const detail = (id: string) => {
  const s = notes.find((n) => n.id === id) ?? { ...notes[0], id, title: "Untitled meeting", source: "recorded" };
  const fresh = !notes.find((n) => n.id === id);
  return {
    ...s,
    scratch: fresh ? "" : "Grant wants AU pricing\nfollow up on HelloWho search costs",
    durationSec: fresh ? 0 : 1834,
    audioPath: fresh ? null : "/Users/me/Glyph/n1.wav",
    segments: fresh
      ? []
      : [
          { text: "Thanks for making the time. I wanted to walk through the pricing we discussed last week.", lang: "en", startMs: 0, endMs: 6000 },
          { text: "Sure. The main question on our side is whether the monthly fee covers hosting.", lang: "en", startMs: 6500, endMs: 12000 },
          { text: "हाँ, hosting और monitoring दोनों included हैं, so there are no surprise bills.", lang: "hi", startMs: 12500, endMs: 19000 },
          { text: "Great. Can you send the revised proposal by Friday?", lang: "en", startMs: 19500, endMs: 23000 },
        ],
    generated: fresh
      ? null
      : {
          summary:
            "Grant confirmed the Australian rollout and asked for a revised proposal with hosting and monitoring itemised. Both sides agreed to keep the deposit structure and revisit search costs once usage data from the first month is in.",
          keyPoints: [
            "The monthly fee covers hosting, monitoring and maintenance; no usage surcharges in year one.",
            "AI search costs depend on query volume; estimate after 30 days of real traffic.",
            "Grant prefers a single invoice per quarter.",
          ],
          decisions: ["Keep the A$150 deposit and roll it into the first invoice.", "Launch with the AU site only."],
          openQuestions: ["Does HelloWho need its own search index?"],
          model: "sarvam-105b",
        },
    actionItems: fresh
      ? []
      : [
          { id: "a1", text: "Send revised proposal with itemised retainer", assignee: "Khush", dueHint: "Fri", source: "ai" },
          { id: "a2", text: "Share first-month usage report", assignee: "Vineet", source: "ai" },
          { id: "a3", text: "Confirm quarterly invoicing with finance", source: "manual" },
        ],
  };
};

let levelTimer: ReturnType<typeof setInterval> | undefined;

export function installMockIpc() {
  mockWindows(q.has("prompt") ? "prompt" : "main");
  let engine: "local" | "cloud" = "local";
  const readiness = (e: "local" | "cloud") => ({
    engine: e,
    ready: true,
    summary: e === "local" ? "Everything runs on this Mac." : "Audio and transcripts go to Sarvam AI.",
    issues: [],
  });
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "get_settings":
          return { ...settings };
        case "set_settings":
          Object.assign(settings, a.kv as Record<string, string>);
          return null;
        case "list_voices":
          return empty ? [] : [{ name: "Rahul Shah", samples: 3, updatedAt: now - 2 * H }];
        case "delete_voice":
          return null;
        case "list_notes":
          return empty ? [] : notes;
        case "list_deleted_notes":
          return empty ? [] : [{ ...notes[4], id: "d1", title: "Test recording", updatedAt: now - 30 * H }];
        case "get_note":
          return detail(a.id as string);
        case "create_note":
          return "new-" + Math.random().toString(36).slice(2, 7);
        case "calendar_connected":
          return !empty;
        case "calendar_accounts":
          return empty ? [] : ["khush@oltaflock.ai"];
        case "calendar_upcoming":
          return empty ? [] : events;
        case "calendar_attendees":
          return ["matt@ryanco.com", "grant@travluxe.com.au"];
        case "credential_status":
          return [
            { id: "sarvam_api_key", present: true },
            { id: "google_oauth_client_id", present: true },
            { id: "google_oauth_client_secret", present: false },
          ];
        case "check_permissions":
          return { mic: "authorized", screen: "denied", accessibility: "denied" };
        case "start_recording":
          levelTimer = setInterval(
            () => emit("recording://level", { rms: 0.15 + Math.random() * 0.6 }),
            120
          );
          return "rec";
        case "stop_recording":
          clearInterval(levelTimer);
          return "/tmp/x.wav";
        case "prompt_current":
          return {
            kind: "detected",
            title: "Weekly sync with Ryan & Co",
            platform: "Google Meet",
            startTs: at(15, 30),
            attendees: ["Matt Ryan", "Vineet Patel", "Amaan"],
            eventId: "e1",
          };
        case "transcribe_recording":
          return [];
        case "get_engine":
          return engine;
        case "set_engine":
          engine = a.engine === "cloud" ? "cloud" : "local";
          return engine;
        case "engine_readiness":
          return readiness(a.engine === "cloud" ? "cloud" : engine);
        case "local_status":
          return {
            ramGb: 36,
            engine,
            whisperModels: [
              { id: "large-v3-q5_0", label: "Whisper large-v3 (5-bit)", sizeMb: 1080, installed: true, recommended: true, selected: true },
            ],
            llmModels: [
              { id: "qwen3:30b-a3b", label: "Qwen3 30B-A3B", sizeMb: 18600, installed: true, recommended: true, selected: true },
              { id: "qwen3:8b", label: "Qwen3 8B", sizeMb: 5200, installed: false, recommended: false, selected: false },
            ],
            ollamaInstalled: true,
            ollamaRunning: true,
            cloudKey: true,
            local: readiness("local"),
            cloud: readiness("cloud"),
          };
        case "calendar_sources":
          return empty
            ? []
            : [
                { id: "apple", kind: "apple", label: "Mac Calendar", state: "ok", message: null, lastSyncMs: now, eventCount: 3 },
                { id: "ics-1", kind: "ics", label: "Outlook (link)", state: "needs_reconnect", message: "This link stopped working. Paste a fresh one.", lastSyncMs: null, eventCount: null },
              ];
        default:
          return null;
      }
    },
    { shouldMockEvents: true }
  );
}
