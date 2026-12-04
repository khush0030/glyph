import type { ReactNode } from "react";
import { Empty } from "./ui";

// Calm empty state. Thin wrapper over the `Empty` primitive in ui.tsx, kept so
// existing imports keep working.
export default function EmptyState({
  icon,
  title,
  body,
  action,
}: {
  icon?: ReactNode;
  title: string;
  body?: string;
  action?: ReactNode;
}) {
  return <Empty icon={icon} title={title} body={body} action={action} />;
}
