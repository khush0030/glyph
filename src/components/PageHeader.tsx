import type { ReactNode } from "react";

// Page title block: serif title + quiet sub-line on the left, actions right.
export default function PageHeader({
  title,
  sub,
  right,
}: {
  title: string;
  sub?: string;
  right?: ReactNode;
}) {
  return (
    <header className="flex items-end justify-between gap-6 mb-8">
      <div className="min-w-0">
        {sub && <div className="text-small text-faint mb-[6px]">{sub}</div>}
        <h1 className="font-serif text-display text-ink">{title}</h1>
      </div>
      {right && <div className="flex items-center gap-2 shrink-0 pb-[4px]">{right}</div>}
    </header>
  );
}
