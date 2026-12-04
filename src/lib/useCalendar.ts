import { useCallback, useEffect, useState } from "react";
import { commands, type CalendarEvent, type CalendarSourceInfo } from "./ipc";

export type CalendarHealth = "none" | "ok" | "attention";

export interface CalendarState {
  /** At least one calendar source is configured. */
  connected: boolean;
  /** Every configured source with its own status. */
  sources: CalendarSourceInfo[];
  /** Connected Google account emails (Gmail sending). */
  accounts: string[];
  events: CalendarEvent[];
  loading: boolean;
  /** Overall: none connected / all fine / at least one source needs attention. */
  health: CalendarHealth;
  /** Plain-English error for an action the user just took (never raw JSON). */
  error: string | null;
  clearError: () => void;
  /** Google sign-in (also the Reconnect action for a Google account). */
  connect: () => Promise<void>;
  /** Disconnect one Google account by email, or all accounts when omitted. */
  disconnect: (email?: string) => Promise<void>;
  removeSource: (id: string) => Promise<void>;
  refresh: () => Promise<void>;
}

/** Strip anything that looks like a raw payload from an error before display. */
export function friendlyError(e: unknown): string {
  const s = String(e ?? "").replace(/^Error:\s*/, "");
  if (!s || /[{}]/.test(s)) return "Something went wrong with the calendar. Try again.";
  return s;
}

export function healthOf(sources: CalendarSourceInfo[]): CalendarHealth {
  if (!sources.length) return "none";
  return sources.some((s) => s.state === "needs_reconnect" || s.state === "error")
    ? "attention"
    : "ok";
}

/** All calendar sources + aggregated events. Per-source failures show up in
 *  `sources[].state`, not as a page-level error, so one broken calendar never
 *  hides the others. */
export function useCalendar(): CalendarState {
  const [sources, setSources] = useState<CalendarSourceInfo[]>([]);
  const [accounts, setAccounts] = useState<string[]>([]);
  const [events, setEvents] = useState<CalendarEvent[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      const [srcs, accts] = await Promise.all([
        commands.calendarSources(),
        commands.calendarAccounts(),
      ]);
      setSources(srcs);
      setAccounts(accts);
      if (srcs.length) {
        try {
          setEvents(await commands.calendarUpcoming());
        } catch {
          // Every source failed: their own statuses explain why.
          setEvents([]);
        }
        // Statuses are updated by the fetch above.
        setSources(await commands.calendarSources());
      } else {
        setEvents([]);
      }
    } catch (e) {
      setError(friendlyError(e));
    } finally {
      setLoading(false);
    }
  }, []);

  const connect = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      await commands.calendarConnect(); // resolves after the browser sign-in
    } catch (e) {
      setError(friendlyError(e));
    } finally {
      setLoading(false);
    }
    await refresh();
  }, [refresh]);

  const disconnect = useCallback(
    async (email?: string) => {
      try {
        await commands.calendarDisconnect(email);
      } finally {
        await refresh();
      }
    },
    [refresh]
  );

  const removeSource = useCallback(
    async (id: string) => {
      try {
        await commands.calendarRemoveSource(id);
      } catch (e) {
        setError(friendlyError(e));
      } finally {
        await refresh();
      }
    },
    [refresh]
  );

  useEffect(() => {
    refresh();
  }, [refresh]);

  return {
    connected: sources.length > 0,
    sources,
    accounts,
    events,
    loading,
    health: healthOf(sources),
    error,
    clearError: () => setError(null),
    connect,
    disconnect,
    removeSource,
    refresh,
  };
}

/** Group events by local day label for the Calendar page. */
export function groupByDay(events: CalendarEvent[]): {
  label: string;
  items: CalendarEvent[];
}[] {
  const groups: { label: string; items: CalendarEvent[] }[] = [];
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const tomorrow = new Date(today);
  tomorrow.setDate(today.getDate() + 1);

  for (const ev of events) {
    const d = new Date(ev.startTs);
    const day = new Date(d);
    day.setHours(0, 0, 0, 0);
    let label: string;
    if (day.getTime() === today.getTime()) {
      label = `Today · ${d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" })}`;
    } else if (day.getTime() === tomorrow.getTime()) {
      label = `Tomorrow · ${d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" })}`;
    } else {
      label = d.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
    }
    const last = groups[groups.length - 1];
    if (last && last.label === label) last.items.push(ev);
    else groups.push({ label, items: [ev] });
  }
  return groups;
}

export function fmtClock(ts: number): { t: string; ampm: string } {
  const d = new Date(ts);
  let h = d.getHours();
  const m = d.getMinutes();
  const ampm = h >= 12 ? "PM" : "AM";
  h = h % 12 || 12;
  return { t: `${h}:${m.toString().padStart(2, "0")}`, ampm };
}
