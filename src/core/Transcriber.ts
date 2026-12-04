// Transcriber — PCM → segments. Cloud: Sarvam AI Saaras batch STT (M2).
// Local (default): Whisper translate + as-spoken passes. Source language = auto; text is English, original_text kept.

export interface Segment {
  text: string;
  /** BCP-47-ish language tag from the STT, e.g. "hi", "en". */
  lang: string;
  startMs: number;
  endMs: number;
  /** False for partial (interim) hypotheses, true once finalized. */
  isFinal: boolean;
}

export interface Transcriber {
  /** Open the STT session. */
  open(): Promise<void>;
  /** Push a frame of 16 kHz mono Int16 PCM. */
  push(pcm: Int16Array): void;
  /** Subscribe to partial + final segments; returns an unsubscribe fn. */
  onSegment(cb: (seg: Segment) => void): () => void;
  /** Flush and close the stream. */
  close(): Promise<void>;
}
