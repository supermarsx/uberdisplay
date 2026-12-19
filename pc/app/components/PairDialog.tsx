"use client";

// "Pair a device": shows the QR code of the host's pairing listener and follows the pairing.
//
// The listener exists only while this dialog is open (`pairing_start` / `pairing_stop`); the
// dialog asks for its state once a second, and a dialog that stops asking has its listener
// closed by the host. The code is replaced when it runs out. Mounted once, in the app shell;
// opened with `openPairDialog()`.

import "./onboarding.css";
import { useCallback, useEffect, useRef, useState } from "react";
import { onOpenPairDialog, type PairingStatus } from "../lib/discovery";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import { useToast } from "./Toast";
import { Hourglass } from "./ui";

type Step = { text: string; state: "done" | "now" | "later" | "failed" };

function stepsOf(status: PairingStatus | null): Step[] {
  const phase = status?.phase ?? "waiting";
  const name = status?.deviceName ?? "the device";
  const paired = phase !== "waiting" && phase !== "locked" && phase !== "closed";
  return [
    { text: paired ? "Code scanned" : "Waiting for a scan", state: paired ? "done" : "now" },
    { text: paired ? `Device ${name} paired` : "Device paired", state: paired ? "done" : "later" },
    {
      text:
        phase === "connected"
          ? `Connected to ${name}`
          : phase === "connectFailed"
            ? `Paired and saved, but connecting failed: ${status?.reason ?? "no reason given"}`
            : paired
              ? `Connecting to ${name}`
              : "Connected",
      state: phase === "connected" ? "done" : phase === "connectFailed" ? "failed" : paired ? "now" : "later",
    },
  ];
}

export default function PairDialog() {
  const toast = useToast();
  const host = useHost();
  const dialog = useRef<HTMLDialogElement>(null);
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<PairingStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const announced = useRef<string | null>(null);

  const start = useCallback(async () => {
    setStarting(true);
    setError(null);
    try {
      setStatus(await invoke<PairingStatus>("pairing_start"));
    } catch (err) {
      setStatus(null);
      setError(describeError(err, "Pairing could not be opened."));
    } finally {
      setStarting(false);
    }
  }, []);

  useEffect(() => onOpenPairDialog(() => setOpen(true)), []);

  useEffect(() => {
    const element = dialog.current;
    if (!element) {
      return;
    }
    if (open && !element.open) {
      element.showModal();
      announced.current = null;
      start();
    } else if (!open && element.open) {
      element.close();
    }
  }, [open, start]);

  // While open: ask once a second. That also tells the host the dialog is still there.
  useEffect(() => {
    if (!open) {
      return;
    }
    const timer = window.setInterval(async () => {
      try {
        const next = await invoke<PairingStatus | null>("pairing_status");
        if (next) {
          setStatus(next);
        }
      } catch (_error) {
        // The next tick asks again; the host closes the listener by itself if this dialog is gone.
      }
    }, 1000);
    return () => window.clearInterval(timer);
  }, [open]);

  // Closing the dialog, or leaving the app, closes the listener.
  useEffect(() => {
    if (!open) {
      return;
    }
    return () => {
      invoke("pairing_stop").catch(() => undefined);
    };
  }, [open]);

  const phase = status?.phase;
  useEffect(() => {
    if (!phase || announced.current === phase) {
      return;
    }
    if (phase === "paired" || phase === "connecting") {
      host.refreshDevices();
    }
    if (phase === "connected") {
      announced.current = phase;
      host.refreshDevices();
      toast(`Paired and connected ${status?.deviceName ?? "the device"}.`, "success");
    } else if (phase === "connectFailed") {
      announced.current = phase;
      host.refreshDevices();
    }
  }, [phase, status?.deviceName, host, toast]);

  const close = () => {
    setOpen(false);
    setStatus(null);
    setError(null);
  };

  const copy = async () => {
    if (!status?.link) {
      return;
    }
    try {
      await navigator.clipboard.writeText(status.link);
      toast("Pairing link copied.", "success");
    } catch (_error) {
      toast("Unable to copy. Select the link and copy it by hand.", "error");
    }
  };

  const showing = status?.active && status.phase === "waiting" && status.qr;
  const ended = status && !status.active && (status.phase === "locked" || status.phase === "closed");
  const seconds = status?.expiresInSeconds ?? 0;

  return (
    <dialog className="sheet" ref={dialog} aria-labelledby="pair-sheet-title" onClose={() => open && close()}>
      <form method="dialog" onSubmit={(event) => event.preventDefault()}>
        <div className="sheet-head">
          <h2 id="pair-sheet-title">Pair a device</h2>
          <p>
            Open UberDisplay on the device, choose Pair with a PC and scan this code. The device and this PC must be on
            the same network.
          </p>
        </div>
        <div className="sheet-body">
          {error && (
            <p className="note error" role="alert">
              {error}
            </p>
          )}
          <div className="pair-layout">
            <div className="pair-code">
              <div className={`pair-qr${showing ? "" : " idle"}`} key={showing ? status.link : "idle"}>
                {showing && status.qr ? (
                  <svg
                    viewBox={`-2 -2 ${status.qr.size + 4} ${status.qr.size + 4}`}
                    role="img"
                    aria-label="Pairing code"
                    shapeRendering="crispEdges"
                  >
                    <path d={status.qr.path} fill="currentColor" />
                  </svg>
                ) : starting || (status?.active && status.phase !== "waiting") ? (
                  <Hourglass size={40} />
                ) : (
                  <span>No code</span>
                )}
              </div>
              {showing && (
                <p className="note" role="timer">
                  {seconds > 0 ? `New code in ${seconds} seconds` : "Making a new code"}
                </p>
              )}
            </div>
            <div className="pair-side">
              <ol className="pair-steps" aria-live="polite">
                {stepsOf(status).map((step) => (
                  <li key={step.text} className={step.state === "later" ? undefined : step.state}>
                    {step.state === "now" && !ended ? (
                      <Hourglass size={16} />
                    ) : (
                      <span className={`dot ${step.state === "done" ? "ok" : step.state === "failed" ? "danger" : "idle"}`} aria-hidden="true" />
                    )}
                    <span>{step.text}</span>
                  </li>
                ))}
              </ol>
              {status?.phase === "locked" && (
                <p className="note error" role="alert">
                  Pairing was closed after {status.maxFailedAttempts} failed attempts. Start again to show a new code.
                </p>
              )}
              {status?.phase === "closed" && <p className="note">Pairing was closed. Start again to show a new code.</p>}
              {status && status.failedAttempts > 0 && status.phase === "waiting" && (
                <p className="note">
                  {status.failedAttempts} of {status.maxFailedAttempts} failed attempts. Pairing closes at {status.maxFailedAttempts}.
                </p>
              )}
              {showing && (
                <label className="field">
                  <span className="field-label">Pairing link</span>
                  <span className="pair-link">
                    <input className="input" readOnly value={status.link} onFocus={(event) => event.target.select()} />
                    <button className="button small" type="button" onClick={copy}>
                      Copy
                    </button>
                  </span>
                  <span className="field-hint">
                    The same as the code, for a device that cannot scan. It works once and only until the code changes.
                  </span>
                </label>
              )}
              {status?.active && (
                <p className="note">
                  This PC listens on port {status.port} only while this dialog is open. Windows Firewall may ask for
                  permission the first time: allow it on private networks, or the device cannot reach this PC.
                </p>
              )}
            </div>
          </div>
        </div>
        <div className="sheet-foot">
          {(ended || error) && (
            <button className="button" type="button" disabled={starting} onClick={start}>
              Start again
            </button>
          )}
          <button className="button primary" type="button" onClick={close}>
            {status?.phase === "connected" || status?.phase === "connectFailed" ? "Done" : "Close"}
          </button>
        </div>
      </form>
    </dialog>
  );
}
