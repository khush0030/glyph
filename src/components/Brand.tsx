// Glyph brand mark: the indigo square + lime ring from design/glyph-logo.svg,
// drawn smaller and paired with a serif wordmark so it sits quietly in chrome.
export function BrandMark({ size = 20 }: { size?: number }) {
  return (
    <span
      className="grid place-items-center shrink-0 shadow-[inset_0_0_0_0.5px_rgba(255,255,255,.12)]"
      style={{
        width: size,
        height: size,
        borderRadius: size * 0.3,
        background: "linear-gradient(150deg,#241C45,#48368E)",
      }}
      aria-hidden
    >
      <span
        className="rounded-full border-lime"
        style={{ width: size * 0.5, height: size * 0.5, borderWidth: Math.max(1.5, size * 0.08) }}
      />
    </span>
  );
}

export default function Brand({ size = 20 }: { size?: number }) {
  return (
    <div className="flex items-center gap-[8px]">
      <BrandMark size={size} />
      <span className="font-serif text-[18px] font-medium tracking-[-0.01em] text-ink">Glyph</span>
    </div>
  );
}
