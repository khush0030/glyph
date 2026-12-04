import { useCallback, useEffect, useState } from "react";
import { Card, Seg } from "./ui";
import {
  commands,
  on,
  EVENTS,
  type DownloadProgress,
  type Engine,
  type LocalStatus,
  type ModelOption,
} from "../lib/ipc";

// Processing switch: Local (default, nothing leaves the Mac) or Cloud (Sarvam).
// Shows readiness for the chosen engine and the one action that fixes each
// gap: install/start Ollama, download a model, or add a Sarvam key.
// Plainly structured on purpose; the redesign styles it.

const btn =
  "text-[12.5px] font-semibold border border-line rounded-[9px] px-[11px] py-[7px] hover:border-faint disabled:opacity-40";

function sizeLabel(mb: number) {
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${mb} MB`;
}

export default function ProcessingSettings({
  fallback,
  onFallback,
}: {
  fallback: string;
  onFallback: (v: string) => void;
}) {
  const [status, setStatus] = useState<LocalStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [starting, setStarting] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setStatus(await commands.localStatus());
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    refresh();
    const uns: Array<() => void> = [];
    on<DownloadProgress>(EVENTS.localDownload, (e) => {
      const p = e.payload;
      setProgress((m) => ({ ...m, [p.id]: p }));
      if (p.done) {
        if (p.error) setError(`Download failed: ${p.error}`);
        refresh();
      }
    }).then((u) => uns.push(u));
    on<Engine>(EVENTS.engineChanged, () => refresh()).then((u) => uns.push(u));
    return () => uns.forEach((u) => u());
  }, [refresh]);

  if (!status) {
    return (
      <Card>
        <div className="px-5 py-[17px] text-[12.5px] text-muted">
          {error ?? "Checking local models…"}
        </div>
      </Card>
    );
  }

  const engine = status.engine;
  const ready = engine === "local" ? status.local : status.cloud;

  async function choose(e: Engine) {
    setError(null);
    try {
      await commands.setEngine(e);
    } catch (err) {
      setError(String(err));
    }
    refresh();
  }

  async function download(kind: "whisper" | "llm", id: string) {
    setError(null);
    setProgress((m) => ({ ...m, [id]: { kind, id, pct: 0, done: false } }));
    try {
      if (kind === "whisper") await commands.downloadWhisperModel(id);
      else await commands.pullLlmModel(id);
    } catch (err) {
      setError(String(err));
    }
    refresh();
  }

  async function startOllama() {
    setStarting(true);
    try {
      const ok = await commands.startOllama();
      if (!ok) setError("Ollama did not start. Open the Ollama app from Applications.");
    } catch (err) {
      setError(String(err));
    } finally {
      setStarting(false);
      refresh();
    }
  }

  async function pick(key: "local_stt_model" | "local_llm_model", id: string) {
    await commands.setSettings({ [key]: id });
    refresh();
  }

  const selWhisper = status.whisperModels.find((m) => m.selected);
  const selLlm = status.llmModels.find((m) => m.selected);

  function action(code: string) {
    switch (code) {
      case "ollama_missing":
        return (
          <button
            type="button"
            className={btn}
            onClick={() => commands.openOllamaDownload().catch((e) => setError(String(e)))}
          >
            Get Ollama
          </button>
        );
      case "ollama_stopped":
        return (
          <button type="button" className={btn} onClick={startOllama} disabled={starting}>
            {starting ? "Starting…" : "Start Ollama"}
          </button>
        );
      case "whisper_missing":
        return selWhisper ? downloadButton("whisper", selWhisper) : null;
      case "llm_missing":
        return selLlm ? downloadButton("llm", selLlm) : null;
      default:
        return null; // sarvam_key_missing: the API keys section is right below
    }
  }

  function downloadButton(kind: "whisper" | "llm", m: ModelOption) {
    const p = progress[m.id];
    const busy = p && !p.done;
    return (
      <button type="button" className={btn} disabled={busy} onClick={() => download(kind, m.id)}>
        {busy ? `Downloading… ${p.pct}%` : `Download${m.sizeMb ? ` (${sizeLabel(m.sizeMb)})` : ""}`}
      </button>
    );
  }

  function modelRow(
    title: string,
    kind: "whisper" | "llm",
    key: "local_stt_model" | "local_llm_model",
    models: ModelOption[]
  ) {
    const sel = models.find((m) => m.selected);
    return (
      <div className="flex items-center justify-between gap-5 px-5 py-[13px] border-b border-line-soft last:border-b-0">
        <div>
          <div className="text-[13px] font-semibold">{title}</div>
          <div className="text-[12px] text-muted mt-[2px]">
            {sel?.installed ? "Downloaded" : "Not downloaded yet"}
            {sel?.recommended ? ` · recommended for ${status!.ramGb} GB RAM` : ""}
          </div>
        </div>
        <div className="flex items-center gap-2">
          <select
            aria-label={title}
            value={sel?.id ?? ""}
            onChange={(e) => pick(key, e.target.value)}
            className="text-[12.5px] border border-line rounded-[9px] px-[8px] py-[6px] bg-bg"
          >
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.label}
                {m.recommended ? " (recommended)" : ""}
              </option>
            ))}
          </select>
          {sel && !sel.installed && downloadButton(kind, sel)}
        </div>
      </div>
    );
  }

  return (
    <Card>
      <div className="px-5 py-[17px] border-b border-line-soft">
        <div className="flex items-center justify-between gap-5">
          <div>
            <div className="text-[15px] font-bold">Processing</div>
            <div className="text-[12.5px] text-muted mt-[2px]">{ready.summary}</div>
          </div>
          <Seg
            options={["Local", "Cloud"]}
            value={engine === "cloud" ? 1 : 0}
            onChange={(i) => choose(i === 1 ? "cloud" : "local")}
          />
        </div>
        <div className="mt-[10px] text-[12.5px]">
          {ready.ready ? (
            <span className="text-green font-semibold">Ready.</span>
          ) : (
            <ul className="flex flex-col gap-[8px]">
              {ready.issues.map((i) => (
                <li key={i.code} className="flex items-center justify-between gap-4">
                  <span className="text-ink">{i.message}</span>
                  {action(i.code)}
                </li>
              ))}
            </ul>
          )}
          {error && <div className="mt-[8px] text-rec">{error}</div>}
        </div>
      </div>

      {engine === "local" && (
        <>
          {modelRow("Speech model (Whisper)", "whisper", "local_stt_model", status.whisperModels)}
          {modelRow("Notes model (Ollama)", "llm", "local_llm_model", status.llmModels)}
          <div className="flex items-center justify-between gap-5 px-5 py-[13px]">
            <div>
              <div className="text-[13px] font-semibold">Cloud fallback</div>
              <div className="text-[12px] text-muted mt-[2px] max-w-[460px]">
                If local processing fails, retry with Sarvam AI (needs your key). Off keeps every
                meeting on this Mac.
              </div>
            </div>
            <Seg
              options={["Off", "On"]}
              value={fallback === "on" ? 1 : 0}
              onChange={(i) => onFallback(i === 1 ? "on" : "off")}
            />
          </div>
        </>
      )}
    </Card>
  );
}
