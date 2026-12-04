import { StopIcon } from "./Icons";

// Stop control shown while recording.
export default function RecordButton({ onStop }: { onStop: () => void }) {
  return (
    <button
      type="button"
      onClick={onStop}
      title="Stop recording (⇧⌘R)"
      className="inline-flex items-center gap-[6px] h-[32px] px-[14px] rounded-full bg-rec text-white text-[13px] font-medium hover:bg-rec/90 transition-colors"
    >
      <StopIcon className="w-[13px] h-[13px]" />
      Stop
    </button>
  );
}
