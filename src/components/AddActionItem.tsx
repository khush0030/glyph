import { useState } from "react";
import { PlusIcon } from "./Icons";

// Manual action-item entry. Enter adds, Escape cancels.
export default function AddActionItem({ onAdd }: { onAdd: (text: string) => void }) {
  const [active, setActive] = useState(false);
  const [value, setValue] = useState("");

  function commit() {
    const t = value.trim();
    if (t) {
      onAdd(t);
      setValue("");
    }
  }

  return active ? (
    <div className="flex items-start gap-3 py-[7px] -mx-2 px-2">
      <span className="mt-[4px] w-[16px] h-[16px] rounded-[5px] border border-dashed border-faint/70 shrink-0" />
      <input
        autoFocus
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit();
          if (e.key === "Escape") {
            setValue("");
            setActive(false);
          }
        }}
        onBlur={() => !value.trim() && setActive(false)}
        placeholder="Add a to-do and press Enter"
        className="flex-1 border-none bg-transparent font-serif text-[17px] leading-[1.55] text-ink outline-none placeholder:text-faint"
      />
    </div>
  ) : (
    <button
      type="button"
      onClick={() => setActive(true)}
      className="flex items-center gap-3 py-[7px] -mx-2 px-2 text-[14px] text-faint hover:text-muted transition-colors"
    >
      <PlusIcon className="w-[16px] h-[16px]" /> Add a to-do
    </button>
  );
}
