// Shared visual pieces from the meeting pop-up, reused across the app so the
// whole UI speaks the same colourful, live language.

type Platform = { color: string; glyph: string };
const PLATFORMS: Record<string, Platform> = {
  Zoom: { color: "#2D8CFF", glyph: "Z" },
  Teams: { color: "#5B5FC7", glyph: "T" },
  "Google Meet": { color: "#1E8E3E", glyph: "M" },
  "Web call": { color: "#2E8058", glyph: "◎" },
};
const FALLBACK: Platform = { color: "#7C6BD6", glyph: "◎" };
const AVATAR_TONES = ["#7C6BD6", "#D9822B", "#2E8058", "#C2556B", "#3B7BD4", "#8A6D3B"];

export function platformOf(name: string | null | undefined): Platform {
  if (!name) return FALLBACK;
  if (PLATFORMS[name]) return PLATFORMS[name];
  if (name.includes("Meet")) return PLATFORMS["Google Meet"];
  if (name.includes("Zoom")) return PLATFORMS.Zoom;
  if (name.includes("Teams")) return PLATFORMS.Teams;
  return FALLBACK;
}

export function initials(name: string) {
  const clean = name.split("@")[0].replace(/[._-]+/g, " ").trim();
  const parts = clean.split(/\s+/).filter(Boolean);
  return ((parts[0]?.[0] ?? "?") + (parts[1]?.[0] ?? "")).toUpperCase();
}
export function avatarTone(name: string) {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return AVATAR_TONES[h % AVATAR_TONES.length];
}
export function displayName(name: string) {
  return name
    .split("@")[0]
    .replace(/[._-]+/g, " ")
    .replace(/\b\w/g, (c) => c.toUpperCase());
}

/** Rounded coloured square with the platform's letter. */
export function PlatformTile({
  platform,
  size = 38,
  color,
  children,
}: {
  platform?: string | null;
  size?: number;
  color?: string;
  children?: React.ReactNode;
}) {
  const p = platformOf(platform);
  return (
    <div
      className="shrink-0 grid place-items-center text-white font-semibold shadow-[inset_0_0_0_0.5px_rgba(255,255,255,.25)]"
      style={{
        width: size,
        height: size,
        borderRadius: Math.round(size * 0.29),
        fontSize: Math.round(size * 0.42),
        background: color ?? p.color,
      }}
    >
      {children ?? p.glyph}
    </div>
  );
}

/** Overlapping initials circles. */
export function AvatarStack({ people, max = 4, size = 26 }: { people: string[]; max?: number; size?: number }) {
  const shown = people.slice(0, max);
  const extra = people.length - shown.length;
  if (shown.length === 0) return null;
  const cls = "rounded-full grid place-items-center font-semibold ring-2 ring-surface tracking-[-0.02em]";
  const st = { width: size, height: size, fontSize: Math.round(size * 0.37) };
  return (
    <div className="flex -space-x-[4px] shrink-0">
      {shown.map((a) => (
        <span key={a} title={a} className={`${cls} text-white`} style={{ ...st, background: avatarTone(a) }}>
          {initials(a)}
        </span>
      ))}
      {extra > 0 && (
        <span className={`${cls} bg-sunken text-muted`} style={st}>
          +{extra}
        </span>
      )}
    </div>
  );
}

/** Small rounded status chip; `live` turns it red with a blinking dot. */
export function StatusPill({ children, live = false }: { children: React.ReactNode; live?: boolean }) {
  return (
    <span
      className={`inline-flex items-center gap-[6px] text-[11.5px] font-medium px-[7px] py-[2px] rounded-full whitespace-nowrap ${
        live ? "bg-rec-soft text-rec" : "bg-indigo-soft text-indigo"
      }`}
    >
      <span className={`w-[6px] h-[6px] rounded-full ${live ? "bg-rec glyph-blink" : "bg-indigo"}`} />
      <span className="tabular-nums">{children}</span>
    </span>
  );
}

/** Red record dot with a soft ping ring. */
export function PingDot({ size = 8 }: { size?: number }) {
  return (
    <span className="relative shrink-0" style={{ width: size, height: size }}>
      <span className="absolute inset-0 rounded-full bg-rec glyph-ping" />
      <span className="absolute inset-0 rounded-full bg-rec" />
    </span>
  );
}

/** Soft blurred colour glow placed in a card's corner. */
export function Glow({ color, className = "-top-16 -left-10" }: { color: string; className?: string }) {
  return (
    <div
      className={`pointer-events-none absolute w-56 h-44 rounded-full opacity-[0.14] blur-2xl ${className}`}
      style={{ background: color }}
    />
  );
}
