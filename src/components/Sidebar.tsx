import Brand from "./Brand";
import { DashboardIcon, CalendarIcon, NotesIcon, SettingsIcon, SunIcon, MoonIcon, LockIcon } from "./Icons";
import { IconButton, Kbd, RecDot } from "./ui";
import type { Page } from "../App";
import { useTheme } from "../lib/useTheme";

const NAV: { page: Page; label: string; Icon: typeof DashboardIcon; key: string }[] = [
  { page: "dashboard", label: "Home", Icon: DashboardIcon, key: "⌘1" },
  { page: "calendar", label: "Calendar", Icon: CalendarIcon, key: "⌘2" },
  { page: "notes", label: "Notes", Icon: NotesIcon, key: "⌘3" },
  { page: "settings", label: "Settings", Icon: SettingsIcon, key: "⌘," },
];

// Source-list sidebar. The top 52px is a draggable title region that leaves
// room for the macOS traffic lights (window uses an overlay title bar).
export default function Sidebar({
  page,
  onNavigate,
  onRecord,
  recordingActive,
  onReturnToRecording,
}: {
  page: Page;
  onNavigate: (p: Page) => void;
  onRecord: () => void;
  recordingActive?: boolean;
  onReturnToRecording?: () => void;
}) {
  // Meeting view is reached via actions, not nav — no nav item highlights then.
  const navActive = NAV.some((n) => n.page === page) ? page : null;
  const { isDark, toggle } = useTheme();
  return (
    <aside className="glyph-sidebar bg-sidebar border-r border-line/70 flex flex-col h-screen">
      <div data-tauri-drag-region className="drag h-[52px] shrink-0" />
      <div className="px-4 pb-5" data-tauri-drag-region>
        <Brand />
      </div>

      <div className="px-3">
        {recordingActive ? (
          <button
            type="button"
            onClick={onReturnToRecording}
            className="w-full flex items-center gap-[9px] h-[34px] px-3 rounded-[8px] bg-rec-soft text-rec text-[14px] font-medium border border-rec/20 hover:border-rec/40 transition-colors"
          >
            <RecDot /> Recording
            <span className="ml-auto text-[12.5px] opacity-80">View</span>
          </button>
        ) : (
          <button
            type="button"
            onClick={onRecord}
            className="group w-full flex items-center gap-[9px] h-[34px] px-3 rounded-[8px] bg-surface border border-line text-ink text-[14px] font-medium shadow-card hover:border-faint/60 transition-colors"
          >
            <span className="w-[8px] h-[8px] rounded-full bg-rec" /> New recording
            <span className="ml-auto opacity-0 group-hover:opacity-100 transition-opacity">
              <Kbd>⇧⌘R</Kbd>
            </span>
          </button>
        )}
      </div>

      <nav className="flex flex-col gap-[1px] px-3 mt-5" aria-label="Main">
        {NAV.map(({ page: p, label, Icon, key }) => {
          const on = navActive === p;
          return (
            <button
              key={p}
              type="button"
              onClick={() => onNavigate(p)}
              aria-current={on ? "page" : undefined}
              className={`group flex items-center gap-[10px] h-[30px] px-[10px] rounded-[7px] text-[14px] w-full text-left transition-colors ${
                on ? "bg-ink/[0.07] text-ink font-medium" : "text-muted hover:text-ink hover:bg-ink/[0.04]"
              }`}
            >
              <Icon className={`w-[16px] h-[16px] shrink-0 ${on ? "text-ink" : "text-faint group-hover:text-muted"}`} />
              {label}
              <span className="ml-auto text-[11.5px] text-faint opacity-0 group-hover:opacity-100 transition-opacity">{key}</span>
            </button>
          );
        })}
      </nav>

      <div className="mt-auto px-4 py-3 flex items-center gap-2 text-micro text-faint">
        <LockIcon className="w-[13px] h-[13px]" />
        <span className="whitespace-nowrap">Private to this Mac</span>
        <IconButton
          label={isDark ? "Switch to light mode" : "Switch to dark mode"}
          onClick={toggle}
          className="ml-auto"
        >
          {isDark ? <SunIcon className="w-[15px] h-[15px]" /> : <MoonIcon className="w-[15px] h-[15px]" />}
        </IconButton>
      </div>
    </aside>
  );
}
