import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import PromptWindow from "./PromptWindow";
import ErrorBoundary from "./components/ErrorBoundary";
import { logClientError } from "./lib/errors";
import { getCurrentWindow } from "@tauri-apps/api/window";
// Self-hosted fonts (bundled into the app, no network). Newsreader is the
// serif for headings + the meeting document; UI text uses the macOS system sans.
import "@fontsource-variable/newsreader/opsz.css";
import "@fontsource-variable/newsreader/opsz-italic.css";
import "@fontsource/noto-sans-devanagari/400.css";
import "@fontsource/noto-sans-devanagari/500.css";
import "@fontsource/noto-sans-devanagari/600.css";
import "./index.css";

async function boot() {
  // Plain-browser UI work (`pnpm dev` without Tauri): install sample-data IPC
  // mocks so every screen renders. Dev-only; tree-shaken from production.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    (await import("./dev/mockIpc")).installMockIpc();
  } else if ("__TAURI_INTERNALS__" in window) {
    // Real shell: transparent window + native vibrancy behind the sidebar.
    document.documentElement.classList.add("tauri");
  }

// The same bundle serves both Tauri windows; pick the root by window label.
// Outside Tauri (plain browser during UI work) getCurrentWindow throws → App.
const isPromptWindow = (() => {
  try {
    return getCurrentWindow().label === "prompt";
  } catch {
    return false;
  }
})();

// Dev only: open /?prompt=starting|detected in a browser to preview the pop-up.
const devPrompt = (() => {
  if (!import.meta.env.DEV) return null;
  const k = new URLSearchParams(location.search).get("prompt");
  if (!k) return null;
  return k === "detected"
    ? { kind: "detected" as const, title: "", platform: "Zoom", startTs: null, attendees: [], eventId: null }
    : { kind: "starting" as const, title: "Weekly sync with Meg", platform: "Google Meet", startTs: Date.now() + 120_000,
        attendees: ["meg.kapsner@example.com", "khush@oltaflock.ai", "vineet@oltaflock.ai", "deepak@oltaflock.ai", "neeraj@oltaflock.ai"], eventId: null };
})();

// Anything that escapes a try/catch lands in the log file, not just devtools.
window.addEventListener("error", (e) => logClientError("window.error", e.error ?? e.message));
window.addEventListener("unhandledrejection", (e) => logClientError("unhandledrejection", e.reason));

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <ErrorBoundary name={isPromptWindow ? "prompt" : "main"}>
      {isPromptWindow || devPrompt ? <PromptWindow preview={devPrompt ?? undefined} /> : <App />}
    </ErrorBoundary>
  </React.StrictMode>
);
}

boot();
