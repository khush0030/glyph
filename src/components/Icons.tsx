// Line icons (1.6 stroke, 24 grid). className controls size; the `ic` class is
// always applied so stroke styling is never lost.
import type { SVGProps } from "react";

type P = SVGProps<SVGSVGElement>;
const I = ({ className = "", children, ...p }: P) => (
  <svg viewBox="0 0 24 24" aria-hidden {...p} className={`ic ${className}`}>
    {children}
  </svg>
);

export const DashboardIcon = (p: P) => (
  <I {...p}>
    <path d="M4 11.5 12 5l8 6.5V19a1 1 0 0 1-1 1h-4.5v-5h-5v5H5a1 1 0 0 1-1-1z" />
  </I>
);
export const CalendarIcon = (p: P) => (
  <I {...p}>
    <rect x="3.5" y="5" width="17" height="15" rx="2.5" />
    <path d="M3.5 9.5h17M8 3v4M16 3v4" />
  </I>
);
export const NotesIcon = (p: P) => (
  <I {...p}>
    <path d="M6 3.5h8.5L19 8v11.5a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1v-15a1 1 0 0 1 1-1z" />
    <path d="M14 3.5V8h5M8.5 12.5h7M8.5 16h4.5" />
  </I>
);
export const SettingsIcon = (p: P) => (
  <I {...p}>
    <path d="M4 7h10M18 7h2M4 17h4M12 17h8" />
    <circle cx="16" cy="7" r="2" />
    <circle cx="10" cy="17" r="2" />
  </I>
);
export const PlusIcon = (p: P) => (
  <I {...p}>
    <path d="M12 5v14M5 12h14" />
  </I>
);
export const RecordDotIcon = (p: P) => (
  <I {...p}>
    <circle cx="12" cy="12" r="8" />
    <circle cx="12" cy="12" r="3.4" fill="currentColor" stroke="none" />
  </I>
);
export const StopIcon = (p: P) => (
  <I {...p}>
    <rect x="7" y="7" width="10" height="10" rx="2" fill="currentColor" stroke="none" />
  </I>
);
export const ChevronRightIcon = (p: P) => (
  <I {...p}>
    <path d="M9.5 6l6 6-6 6" />
  </I>
);
export const ChevronDownIcon = (p: P) => (
  <I {...p}>
    <path d="M6 9.5l6 6 6-6" />
  </I>
);
export const CheckIcon = (p: P) => (
  <I strokeWidth={2.2} {...p}>
    <path d="M5 12.5l4.5 4.5L19 7.5" />
  </I>
);
export const MicIcon = (p: P) => (
  <I {...p}>
    <rect x="9" y="3" width="6" height="11" rx="3" />
    <path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21" />
  </I>
);
export const SpeakerIcon = (p: P) => (
  <I {...p}>
    <path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z" />
    <path d="M15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11" />
  </I>
);
export const KeyIcon = (p: P) => (
  <I {...p}>
    <circle cx="8" cy="15" r="4" />
    <path d="M11 12l8-8M16 7l2.5 2.5M14 9l2 2" />
  </I>
);
export const ShieldIcon = (p: P) => (
  <I {...p}>
    <path d="M12 3.5 5 6v5.5c0 4.2 3 7.6 7 9 4-1.4 7-4.8 7-9V6z" />
  </I>
);
export const MailIcon = (p: P) => (
  <I {...p}>
    <rect x="3.5" y="5.5" width="17" height="13" rx="2" />
    <path d="m4 7 8 6 8-6" />
  </I>
);
export const DocIcon = (p: P) => (
  <I {...p}>
    <path d="M7 3.5h7l4 4V20a.5.5 0 0 1-.5.5h-10.5a.5.5 0 0 1-.5-.5V4a.5.5 0 0 1 .5-.5z" />
    <path d="M14 3.5v4h4" />
  </I>
);
export const FolderIcon = (p: P) => (
  <I {...p}>
    <path d="M3.5 7a1.5 1.5 0 0 1 1.5-1.5h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v8.5a1.5 1.5 0 0 1-1.5 1.5H5a1.5 1.5 0 0 1-1.5-1.5z" />
  </I>
);
export const RefreshIcon = (p: P) => (
  <I {...p}>
    <path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3M19.5 4.5v4h-4" />
  </I>
);
export const SparkleIcon = (p: P) => (
  <I {...p}>
    <path d="M12 4v4M12 16v4M4 12h4M16 12h4M7 7l1.8 1.8M15.2 15.2 17 17M7 17l1.8-1.8M15.2 8.8 17 7" />
  </I>
);
export const TrashIcon = (p: P) => (
  <I {...p}>
    <path d="M5 7h14M10 7V4.5h4V7M6.5 7l.8 12a1.5 1.5 0 0 0 1.5 1.4h6.4a1.5 1.5 0 0 0 1.5-1.4l.8-12" />
  </I>
);
export const SunIcon = (p: P) => (
  <I {...p}>
    <circle cx="12" cy="12" r="3.8" />
    <path d="M12 2.5v2M12 19.5v2M4.6 4.6 6 6M18 18l1.4 1.4M2.5 12h2M19.5 12h2M4.6 19.4 6 18M18 6l1.4-1.4" />
  </I>
);
export const MoonIcon = (p: P) => (
  <I {...p}>
    <path d="M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z" />
  </I>
);
export const LockIcon = (p: P) => (
  <I {...p}>
    <rect x="5" y="10.5" width="14" height="10" rx="2" />
    <path d="M8 10.5V8a4 4 0 0 1 8 0v2.5" />
  </I>
);
