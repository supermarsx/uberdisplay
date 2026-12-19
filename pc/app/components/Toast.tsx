"use client";

import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { FailureDetails } from "./Failure";

export type ToastTone = "info" | "success" | "warning" | "error";

export type ToastState =
  | {
      message: string;
      type?: ToastTone;
    }
  | null;

/** For a failure: the error itself (its Details are one click away) and what was attempted. */
export type ToastFailure = { error?: unknown; what?: string };

type ToastItem = { id: number; message: string; tone: ToastTone; failure?: ToastFailure };

type PushToast = (message: string, type?: ToastTone, failure?: ToastFailure) => void;

const ToastContext = createContext<PushToast | null>(null);

const TONE_LABEL: Record<ToastTone, string> = {
  info: "Notice",
  success: "Done",
  warning: "Warning",
  error: "Error",
};

/**
 * Holds the toast stack for the whole window. An error is announced at once and stays until it
 * is closed: it is never hidden by a timer or pushed out by newer notices.
 */
export function ToastProvider({ children }: { children: React.ReactNode }) {
  const [items, setItems] = useState<ToastItem[]>([]);
  const nextId = useRef(1);
  const timers = useRef(new Map<number, ReturnType<typeof setTimeout>>());

  const dismiss = useCallback((id: number) => {
    const timer = timers.current.get(id);
    if (timer) {
      clearTimeout(timer);
      timers.current.delete(id);
    }
    setItems((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const push = useCallback<PushToast>(
    (message, type = "info", failure) => {
      const id = nextId.current++;
      // Keep the stack short: every error, and the newest three of the rest.
      setItems((prev) => {
        const next = [...prev, { id, message, tone: type, failure }];
        const passing = next.filter((item) => item.tone !== "error");
        const drop = new Set(passing.slice(0, Math.max(0, passing.length - 3)).map((item) => item.id));
        return next.filter((item) => !drop.has(item.id));
      });
      if (type !== "error") {
        timers.current.set(id, setTimeout(() => dismiss(id), type === "warning" ? 5200 : 3800));
      }
    },
    [dismiss]
  );

  useEffect(() => {
    const pending = timers.current;
    return () => {
      pending.forEach((timer) => clearTimeout(timer));
      pending.clear();
    };
  }, []);

  return (
    <ToastContext.Provider value={push}>
      {children}
      <div className="toast-stack" aria-label="Notifications">
        {items.map((item) => (
          <div
            key={item.id}
            className={`toast toast--${item.tone}`}
            role={item.tone === "error" ? "alert" : "status"}
          >
            <span className="toast-dot" aria-hidden="true" />
            <div className="toast-text">
              <span className="toast-title">{TONE_LABEL[item.tone]}</span>
              <span className="toast-body">{item.message}</span>
              {item.failure?.error !== undefined && <FailureDetails what={item.failure.what} error={item.failure.error} />}
            </div>
            <button
              className="toast-close"
              type="button"
              aria-label="Dismiss notification"
              onClick={() => dismiss(item.id)}
            >
              <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true">
                <path d="M2 2l8 8M10 2l-8 8" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
              </svg>
            </button>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}

/** `const toast = useToast(); toast("Saved.", "success")` */
export function useToast(): PushToast {
  const push = useContext(ToastContext);
  if (!push) {
    throw new Error("useToast must be used inside ToastProvider");
  }
  return push;
}

type ToastProps = {
  toast: ToastState;
  onClear: () => void;
};

/**
 * The earlier per-page API (`<Toast toast={toast} onClear={...} />`), kept so code written
 * against it still works: it hands the message to the shared stack.
 */
export default function Toast({ toast, onClear }: ToastProps) {
  const push = useContext(ToastContext);
  useEffect(() => {
    if (!toast || !push) {
      return;
    }
    push(toast.message, toast.type ?? "info");
    onClear();
  }, [toast, push, onClear]);
  return null;
}
