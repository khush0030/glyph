import { Component, type ErrorInfo, type ReactNode } from "react";
import { logClientError } from "../lib/errors";

/** Catches render errors so one broken view can't blank the whole window.
 *  Plain on purpose: the redesign restyles it. */
export default class ErrorBoundary extends Component<
  { name: string; children: ReactNode },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    logClientError(`boundary:${this.props.name}`, `${error.message}\n${info.componentStack ?? ""}`);
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div role="alert" className="h-screen w-screen flex flex-col items-center justify-center gap-3 p-6 text-center">
        <div className="text-[15px] font-semibold">Something went wrong.</div>
        <div className="text-[13px] opacity-70">
          Your notes and recordings are safe. Reload to continue.
        </div>
        <button
          type="button"
          onClick={() => window.location.reload()}
          className="text-[13px] font-semibold px-3 py-[6px] rounded-[8px] border"
        >
          Reload
        </button>
      </div>
    );
  }
}
