"use client";

// The shared ways a view says that something failed, is out of date or cannot be used.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { IpcError, describeError, invoke, reportEvent } from "../lib/tauri";

/**
 * A failure shown where the content would be: what failed, the reason, what to do, and
 * Retry. `stale` says the values still shown are the last good ones.
 */
export function InlineError({
  what,
  error,
  onRetry,
  retrying,
  stale,
  severity = "error",
}: {
  what: string;
  error: unknown;
  onRetry?: () => void;
  retrying?: boolean;
  stale?: boolean;
  severity?: "error" | "warning";
}) {
  const hint = error instanceof IpcError ? error.hint : undefined;
  const reason = error instanceof IpcError ? error.message : describeError(error, "No reason was given.");
  return (
    <div className={`inline-error ${severity}`} role={severity === "error" ? "alert" : "status"}>
      <div className="inline-error-text">
        <strong>{what}</strong>
        <span>{reason}</span>
        {hint && <span className="inline-error-hint">{hint}</span>}
        {stale && <span className="inline-error-hint">The values shown are the last ones that were read and may be out of date.</span>}
      </div>
      {onRetry && (
        <button className="button small" type="button" onClick={onRetry} disabled={retrying}>
          {retrying ? "Trying" : "Retry"}
        </button>
      )}
    </div>
  );
}

/** Marks content that was not refreshed: "Out of date" beside a title. */
export function StaleMark({ since }: { since?: number | null }) {
  return (
    <span className="stale-mark" title={since ? `Last read ${new Date(since).toLocaleTimeString()}` : undefined}>
      Out of date
    </span>
  );
}

/** A control that cannot be used, with the reason next to it and as its tooltip. */
export function DisabledReason({ reason, children }: { reason?: string | null; children: ReactNode }) {
  if (!reason) {
    return <>{children}</>;
  }
  return (
    <span className="disabled-reason" title={reason}>
      {children}
      <span className="disabled-reason-text">{reason}</span>
    </span>
  );
}

export type Loadable<T> = {
  /** The last value that was read; kept when a later read fails. */
  value: T | null;
  /** Nothing was read yet. */
  loading: boolean;
  /** A read is running (the first one or a refresh). */
  busy: boolean;
  /** The last read failed. With a `value`, that value is out of date. */
  error: IpcError | null;
  stale: boolean;
  readAt: number | null;
  reload: () => void;
};

/**
 * Reads one command and keeps the last good value: loading until the first answer, the value
 * after it, and on a failed refresh the old value marked stale together with the error. Reads
 * do not overlap; `intervalMs` repeats the read while the window is visible.
 */
export function useLoadable<T>(command: string, args?: Record<string, unknown>, options: { intervalMs?: number; enabled?: boolean } = {}): Loadable<T> {
  const [state, setState] = useState<Omit<Loadable<T>, "reload">>({
    value: null,
    loading: true,
    busy: false,
    error: null,
    stale: false,
    readAt: null,
  });
  const running = useRef(false);
  const alive = useRef(true);
  const key = JSON.stringify(args ?? null);
  const enabled = options.enabled ?? true;
  const [tick, setTick] = useState(0);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  useEffect(() => {
    if (!enabled) {
      return;
    }
    let cancelled = false;
    const read = async () => {
      if (running.current) {
        return;
      }
      running.current = true;
      setState((previous) => ({ ...previous, busy: true }));
      try {
        const value = await invoke<T>(command, args);
        if (!cancelled && alive.current) {
          setState({ value, loading: false, busy: false, error: null, stale: false, readAt: Date.now() });
        }
      } catch (err) {
        if (!cancelled && alive.current) {
          setState((previous) => ({
            ...previous,
            loading: false,
            busy: false,
            error: err as IpcError,
            stale: previous.value !== null,
          }));
        }
      } finally {
        running.current = false;
      }
    };
    void read();
    if (!options.intervalMs) {
      return () => {
        cancelled = true;
      };
    }
    const timer = window.setInterval(() => {
      if (!document.hidden) {
        void read();
      }
    }, options.intervalMs);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
    // `args` is compared by content through `key`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [command, key, enabled, options.intervalMs, tick]);

  return { ...state, reload: () => setTick((value) => value + 1) };
}

/**
 * Runs one action at a time: a second call while the first is running is ignored, so a
 * double click cannot start it twice. `busy` names the action that is running.
 */
export function useAction() {
  const [busy, setBusy] = useState<string | null>(null);
  const running = useRef<string | null>(null);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const run = async <T,>(name: string, action: () => Promise<T>): Promise<{ ok: true; value: T } | { ok: false; error: unknown; skipped?: boolean }> => {
    if (running.current) {
      return { ok: false, error: new IpcError("ui.busy", "Another action is still running."), skipped: true };
    }
    running.current = name;
    setBusy(name);
    try {
      return { ok: true, value: await action() };
    } catch (error) {
      return { ok: false, error };
    } finally {
      running.current = null;
      if (alive.current) {
        setBusy(null);
      }
    }
  };
  return { busy, run };
}

/**
 * Installs the window-wide handlers: an error or a rejected promise nobody handled is
 * written to the diagnostics event log (at most one line a second, so a loop cannot flood it).
 */
export function GlobalErrorHandlers() {
  useEffect(() => {
    let last = 0;
    const report = (code: string, message: string) => {
      const now = Date.now();
      if (now - last < 1000) {
        return;
      }
      last = now;
      void reportEvent("error", code, message);
    };
    const onError = (event: ErrorEvent) => {
      // Resource load failures and the benign ResizeObserver notice are not app errors.
      if (!event.message || /ResizeObserver loop/.test(event.message)) {
        return;
      }
      report("window.error", `${event.message}${event.filename ? ` (${event.filename.split("/").pop()}:${event.lineno})` : ""}`);
    };
    const onRejection = (event: PromiseRejectionEvent) => {
      const reason = event.reason;
      const command = reason instanceof IpcError && reason.command ? ` in ${reason.command}` : "";
      report("window.unhandledRejection", `A failure was not handled${command}: ${describeError(reason, "no reason given")}`);
    };
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onRejection);
    return () => {
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onRejection);
    };
  }, []);
  return null;
}

type StoreNotice = { store: string; file: string; reason: string; backup: string | null; atMs: number };

/**
 * Tells the owner when a settings file could not be read at startup and defaults are in use:
 * which one, why, and where the old file was kept.
 */
export function StoreNotices() {
  const [notices, setNotices] = useState<StoreNotice[]>([]);
  useEffect(() => {
    let cancelled = false;
    invoke<StoreNotice[]>("store_notices")
      .then((found) => {
        if (!cancelled) {
          setNotices(found ?? []);
        }
      })
      .catch(() => {
        // No backend, or an older one: nothing to show.
      });
    return () => {
      cancelled = true;
    };
  }, []);
  if (notices.length === 0) {
    return null;
  }
  return (
    <div className="banner warning" role="alert">
      <div>
        <p>
          <strong>
            {notices.length === 1 ? "A settings file could not be read. Its defaults are in use." : "Some settings files could not be read. Their defaults are in use."}
          </strong>
        </p>
        <ul className="banner-list">
          {notices.map((notice) => (
            <li key={notice.file}>
              {notice.store} ({notice.file}): {notice.reason}.{" "}
              {notice.backup ? `The old file was kept as ${notice.backup} in the app data folder.` : "The old file could not be kept."}
            </li>
          ))}
        </ul>
      </div>
      <button
        className="button small"
        type="button"
        onClick={() => {
          setNotices([]);
          invoke("dismiss_store_notices").catch(() => {});
        }}
      >
        Dismiss
      </button>
    </div>
  );
}
