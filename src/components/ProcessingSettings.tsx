import { useCallback, useEffect, useState } from "react";
import { Banner, Btn, Card, Pill, Row, Seg, Switch } from "./ui";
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
// Built from the Quiet paper primitives (Card, Row, Btn, Pill, Banner).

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
        <div className={`px-5 py-4 text-small ${error ? "text-rec" : "text-muted"}`}>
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
          <Btn sm onClick={() => commands.openOllamaDownload().catch((e) => setError(String(e)))}>
            Get Ollama
          </Btn>
        );
      case "ollama_stopped":
        return (
          <Btn sm onClick={startOllama} disabled={starting}>
            {starting ? "Starting…" : "Start Ollama"}
          </Btn>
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
      <Btn sm disabled={busy} onClick={() => download(kind, m.id)}>
        {busy ? `Downloading… ${p.pct}%` : `Download${m.sizeMb ? ` (${sizeLabel(m.sizeMb)})` : ""}`}
      </Btn>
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
      <Row
        title={title}
        desc={
          <>
            {sel?.installed ? "Downloaded" : "Not downloaded yet"}
            {sel?.recommended ? ` · recommended for ${status!.ramGb} GB of memory` : ""}
          </>
        }
        control={
          <div className="flex items-center gap-2">
            <select
              aria-label={title}
              value={sel?.id ?? ""}
              onChange={(e) => pick(key, e.target.value)}
              className="field h-[28px] py-0 text-[13.5px] w-auto max-w-[230px]"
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
        }
      />
    );
  }

  return (
    <Card>
      <Row
        title="Where meetings are processed"
        desc={ready.summary}
        control={
          <Seg
            options={["Local", "Cloud"]}
            value={engine === "cloud" ? 1 : 0}
            onChange={(i) => choose(i === 1 ? "cloud" : "local")}
          />
        }
      >
        <div className="mt-3">
          {ready.ready ? (
            <Pill tone="ok">Ready</Pill>
          ) : (
            <ul className="flex flex-col gap-2">
              {ready.issues.map((i) => (
                <li key={i.code}>
                  <Banner tone="warn" action={action(i.code)}>
                    {i.message}
                  </Banner>
                </li>
              ))}
            </ul>
          )}
          {error && (
            <Banner tone="error" className="mt-2">
              {error}
            </Banner>
          )}
        </div>
      </Row>

      {engine === "local" && (
        <>
          {modelRow("Speech model (Whisper)", "whisper", "local_stt_model", status.whisperModels)}
          {modelRow("Notes model (Ollama)", "llm", "local_llm_model", status.llmModels)}
          <Row
            title="Cloud fallback"
            desc="If local processing fails, retry with Sarvam AI (needs your key). Off keeps every meeting on this Mac."
            control={
              <Switch
                label="Cloud fallback"
                checked={fallback === "on"}
                onChange={(v) => onFallback(v ? "on" : "off")}
              />
            }
          />
        </>
      )}
    </Card>
  );
}
