"use client";

// Catches a view that throws while it draws, so the rest of the window keeps working.
// The failure is shown in place with what happened, "Reload view" and "Copy details", and
// is written to the diagnostics event log.

import { Component, type ErrorInfo, type ReactNode } from "react";
import { reportEvent } from "../lib/tauri";

type Props = {
  /** What failed, in words: "The Devices view", "This card". */
  what: string;
  /** Changing it clears the error: the route for a view. */
  resetKey?: string;
  /** Replaces the default "Reload view": the shell reloads the whole window. */
  onReload?: () => void;
  reloadLabel?: string;
  compact?: boolean;
  children: ReactNode;
};

type State = { error: Error | null; stack: string; copied: "no" | "yes" | "failed" };

export default class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null, stack: "", copied: "no" };

  static getDerivedStateFromError(error: unknown): Partial<State> {
    return { error: error instanceof Error ? error : new Error(String(error)), copied: "no" };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    this.setState({ stack: info.componentStack ?? "" });
    void reportEvent("error", "view.crashed", `${this.props.what} failed to draw: ${error.message}`);
  }

  componentDidUpdate(previous: Props) {
    if (this.state.error && previous.resetKey !== this.props.resetKey) {
      this.setState({ error: null, stack: "", copied: "no" });
    }
  }

  details(): string {
    const { error, stack } = this.state;
    return [
      `${this.props.what} failed to draw.`,
      `Message: ${error?.message ?? "none"}`,
      `Where: ${typeof window !== "undefined" ? window.location.pathname : "unknown"}`,
      `When: ${new Date().toISOString()}`,
      error?.stack ? `Stack:\n${error.stack}` : "",
      stack ? `Components:${stack}` : "",
    ]
      .filter(Boolean)
      .join("\n");
  }

  copy = async () => {
    try {
      await navigator.clipboard.writeText(this.details());
      this.setState({ copied: "yes" });
    } catch (_error) {
      this.setState({ copied: "failed" });
    }
  };

  reload = () => {
    if (this.props.onReload) {
      this.props.onReload();
      return;
    }
    this.setState({ error: null, stack: "", copied: "no" });
  };

  render() {
    const { error, copied } = this.state;
    if (!error) {
      return this.props.children;
    }
    return (
      <div className={`failure${this.props.compact ? " compact" : ""}`} role="alert">
        <h2 className="failure-title">{this.props.what} could not be shown</h2>
        <p className="failure-reason">{error.message || "It stopped with an error that has no message."}</p>
        <p className="note">
          The rest of the app keeps running; streams and connections are not affected. The failure is in the event log under
          Diagnostics.
        </p>
        <div className="failure-actions">
          <button className="button primary small" type="button" onClick={this.reload}>
            {this.props.reloadLabel ?? "Reload view"}
          </button>
          <button className="button small" type="button" onClick={this.copy}>
            {copied === "yes" ? "Details copied" : "Copy details"}
          </button>
        </div>
        {copied === "failed" && (
          <pre className="failure-details" tabIndex={0}>
            {this.details()}
          </pre>
        )}
      </div>
    );
  }
}
