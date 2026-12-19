"use client";

// Catches a view that throws while it draws, so the rest of the window keeps working.
// The failure is shown in place with what happened, "Reload view" and "Copy details", and
// is written to the diagnostics event log.

import { Component, type ErrorInfo, type ReactNode } from "react";
import { failureDetails, reportEvent } from "../lib/tauri";
import { FailureDetails } from "./Failure";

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

type State = { error: Error | null; stack: string };

export default class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null, stack: "" };

  static getDerivedStateFromError(error: unknown): Partial<State> {
    return { error: error instanceof Error ? error : new Error(String(error)) };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    this.setState({ stack: info.componentStack ?? "" });
    void reportEvent(
      "error",
      "view.crashed",
      `${this.props.what} failed to draw: ${error.message}\n${failureDetails(error, `Drawing ${this.props.what}`, info.componentStack)}`,
      undefined,
      6000
    );
  }

  componentDidUpdate(previous: Props) {
    if (this.state.error && previous.resetKey !== this.props.resetKey) {
      this.setState({ error: null, stack: "" });
    }
  }

  reload = () => {
    if (this.props.onReload) {
      this.props.onReload();
      return;
    }
    this.setState({ error: null, stack: "" });
  };

  render() {
    const { error, stack } = this.state;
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
        </div>
        {/* Code, message, time, where it was, the stack of the throw and the component stack; Copy details inside. */}
        <FailureDetails what={`Drawing ${this.props.what} (${typeof window !== "undefined" ? window.location.pathname : "unknown"})`} error={error} componentStack={stack} />
      </div>
    );
  }
}
