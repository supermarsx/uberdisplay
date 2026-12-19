"use client";

// The one way a view shows an explanatory or status notice: what the state is and what it
// means. Not for the failure of an action (that is `InlineError`, which stays until it is
// resolved or closed).
//
// A notice can be closed. Closing is remembered per notice and per state it describes
// (`stateKey`), so the notice comes back when the state changes, for example when the service
// becomes installed and later goes missing again. "Don't show again" (only on notices that are
// purely explanatory) keeps it closed whatever the state. Closing never hides the state: a
// one-line chip stays in its place, and a click on it opens the full text again. Settings has
// "Show dismissed notices again".

import { useCallback, useEffect, useLayoutEffect, useState, type ReactNode } from "react";

export type NoticeTone = "info" | "ok" | "warning" | "error";

/** Prefix of the stored dismissals, one key per notice. */
export const NOTICE_KEY_PREFIX = "uberdisplay.notice.";
const RESET_EVENT = "uberdisplay:notices-reset";

type Stored = { state?: string; forever?: boolean };

/** Whether a stored dismissal applies to the notice in this state. Exported for its test. */
export function isDismissed(stored: Stored | null, stateKey: string): boolean {
  if (!stored) {
    return false;
  }
  return stored.forever === true || stored.state === stateKey;
}

function read(id: string): Stored | null {
  try {
    const text = window.localStorage.getItem(NOTICE_KEY_PREFIX + id);
    return text ? (JSON.parse(text) as Stored) : null;
  } catch (_error) {
    return null;
  }
}

function write(id: string, value: Stored | null) {
  try {
    if (value) {
      window.localStorage.setItem(NOTICE_KEY_PREFIX + id, JSON.stringify(value));
    } else {
      window.localStorage.removeItem(NOTICE_KEY_PREFIX + id);
    }
  } catch (_error) {
    // Storage is not available: the notice is closed for as long as the view is open.
  }
}

/** How many notices are dismissed now. */
export function dismissedNoticeCount(): number {
  try {
    return Object.keys(window.localStorage).filter((key) => key.startsWith(NOTICE_KEY_PREFIX)).length;
  } catch (_error) {
    return 0;
  }
}

/** Shows every dismissed notice again, in this window and the views that are open. */
export function resetDismissedNotices(): number {
  let count = 0;
  try {
    for (const key of Object.keys(window.localStorage)) {
      if (key.startsWith(NOTICE_KEY_PREFIX)) {
        window.localStorage.removeItem(key);
        count += 1;
      }
    }
  } catch (_error) {
    // Nothing was stored.
  }
  window.dispatchEvent(new Event(RESET_EVENT));
  return count;
}

const useIsomorphicLayoutEffect = typeof window === "undefined" ? useEffect : useLayoutEffect;

const TONE_ROLE: Record<NoticeTone, "status" | "alert"> = { info: "status", ok: "status", warning: "status", error: "alert" };

export function Notice({
  id,
  stateKey = "",
  tone = "info",
  title,
  children,
  actions,
  dismiss = "close",
  className,
}: {
  /** Stable name of the notice, e.g. "driver.readiness". */
  id: string;
  /** A short token for the state it describes (never the text): "serviceMissing", "streaming". */
  stateKey?: string;
  tone?: NoticeTone;
  /** One line: the state. Also the chip's text once it is closed. */
  title: ReactNode;
  /** What it means and what to do. */
  children?: ReactNode;
  /** Buttons or links beside the text. */
  actions?: ReactNode;
  /** "close": × only. "forever": × and "Don't show again" (purely explanatory notices). "none": cannot be closed. */
  dismiss?: "close" | "forever" | "none";
  className?: string;
}) {
  const [dismissed, setDismissed] = useState(false);
  const [forever, setForever] = useState(false);

  const load = useCallback(() => {
    const stored = read(id);
    setDismissed(dismiss !== "none" && isDismissed(stored, stateKey));
    setForever(stored?.forever === true);
  }, [id, stateKey, dismiss]);

  useIsomorphicLayoutEffect(() => {
    load();
  }, [load]);

  useEffect(() => {
    window.addEventListener(RESET_EVENT, load);
    return () => window.removeEventListener(RESET_EVENT, load);
  }, [load]);

  const close = (always: boolean) => {
    write(id, always ? { forever: true } : { state: stateKey });
    setForever(always);
    setDismissed(true);
  };

  const reopen = () => {
    write(id, null);
    setForever(false);
    setDismissed(false);
  };

  if (dismissed) {
    return (
      <button
        type="button"
        className={`notice-chip ${tone}${className ? ` ${className}` : ""}`}
        aria-expanded={false}
        title={forever ? "Hidden for good. Click to show the explanation again." : "Click to show the explanation again."}
        onClick={reopen}
      >
        <span className="notice-dot" aria-hidden="true" />
        <span className="notice-chip-text">{title}</span>
        <span className="notice-chip-info" aria-hidden="true">
          i
        </span>
        <span className="sr-only">Show the explanation</span>
      </button>
    );
  }

  return (
    <div className={`notice ${tone}${className ? ` ${className}` : ""}`} role={TONE_ROLE[tone]} data-notice={id}>
      <span className="notice-dot" aria-hidden="true" />
      <div className="notice-text">
        <strong>{title}</strong>
        {children && <span className="notice-body">{children}</span>}
      </div>
      {(actions || dismiss === "forever") && (
        <div className="notice-actions">
          {actions}
          {dismiss === "forever" && (
            <button className="button small quiet" type="button" onClick={() => close(true)}>
              Don&apos;t show again
            </button>
          )}
        </div>
      )}
      {dismiss !== "none" && (
        <button className="notice-close" type="button" aria-label="Close this notice" title="Close. It comes back when this changes." onClick={() => close(false)}>
          <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true">
            <path d="M2 2l8 8M10 2l-8 8" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
          </svg>
        </button>
      )}
    </div>
  );
}
