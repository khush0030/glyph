import { Component, type ErrorInfo, type ReactNode } from "react";
import { logClientError } from "../lib/errors";
import { Btn } from "./ui";

/** Catches render errors so one broken view can't blank the whole window.
 *  Uses the Quiet paper tokens so it reads as part of the app. */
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
      <div role="alert" className="h-screen w-screen grid place-items-center bg-bg p-6">
        <div className="max-w-[380px] text-center animate-fade">
          <h1 className="font-serif text-title text-ink">Something went wrong.</h1>
          <p className="text-small text-muted mt-2">
            Your notes and recordings are safe. Reload to continue.
          </p>
          <Btn variant="primary" className="mt-5" onClick={() => window.location.reload()}>
            Reload
          </Btn>
        </div>
      </div>
    );
  }
}
