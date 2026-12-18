"use client";

// Custom window chrome for the frameless host window (tauri.conf.json: decorations false).
//
// - The bar is a drag region: the Tauri runtime starts a window drag on mousedown and
//   toggles maximise on double-click for any element carrying `data-tauri-drag-region`.
// - Windows and Linux get minimise / maximise-restore / close at the right, in that order.
//   macOS gets close / minimise / zoom discs at the left.
// - Every Tauri call is guarded, so in a plain browser the bar is just a header.

import Link from "next/link";
import { useCallback, useEffect, useState } from "react";
import { useHost } from "../lib/host";
import { isTauri } from "../lib/tauri";
import { useTheme, type ThemeChoice } from "../lib/theme";
import { ThemeIcon } from "./icons";

export type ChromeOs = "windows" | "macos" | "linux";

const guessOs = (): ChromeOs => {
  const hint = `${navigator.userAgent} ${navigator.platform}`.toLowerCase();
  if (hint.includes("mac")) return "macos";
  if (hint.includes("win")) return "windows";
  return "linux";
};

const parseOs = (value: string | null): ChromeOs | null =>
  value === "windows" || value === "macos" || value === "linux" ? value : null;

/**
 * Which window chrome to draw, and the window's state. Outside Tauri there is no window to
 * control: `controls` is false unless the page is opened with `?os=windows|macos|linux`,
 * which previews that platform's layout in a browser.
 */
function useWindowChrome() {
  const [os, setOs] = useState<ChromeOs | null>(null);
  const [controls, setControls] = useState(false);
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const root = document.documentElement;
    let disposed = false;
    const cleanups: Array<() => void> = [];

    const applyOs = (value: ChromeOs) => {
      if (!disposed) {
        setOs(value);
        root.dataset.os = value;
      }
    };

    if (!isTauri()) {
      const preview = parseOs(new URLSearchParams(window.location.search).get("os"));
      root.dataset.shell = "browser";
      applyOs(preview ?? guessOs());
      setControls(preview !== null);
      return;
    }

    root.dataset.shell = "tauri";
    applyOs(guessOs());
    setControls(true);

    (async () => {
      try {
        const { type } = await import("@tauri-apps/api/os");
        const kind = await type();
        applyOs(kind === "Darwin" ? "macos" : kind === "Windows_NT" ? "windows" : "linux");
      } catch (_error) {
        // The user-agent guess stands.
      }
    })();

    (async () => {
      try {
        const { appWindow } = await import("@tauri-apps/api/window");
        const syncMaximized = async () => {
          try {
            const value = await appWindow.isMaximized();
            if (!disposed) {
              setMaximized(value);
              root.dataset.maximized = String(value);
            }
          } catch (_error) {
            // Leave the last known state.
          }
        };
        await syncMaximized();
        const unlistenResize = await appWindow.onResized(syncMaximized);
        const unlistenFocus = await appWindow.onFocusChanged(({ payload }) => {
          root.dataset.focused = String(payload);
        });
        if (disposed) {
          unlistenResize();
          unlistenFocus();
        } else {
          cleanups.push(unlistenResize, unlistenFocus);
        }
      } catch (_error) {
        // No window API: controls stay visible but do nothing harmful.
      }
    })();

    return () => {
      disposed = true;
      cleanups.forEach((cleanup) => cleanup());
    };
  }, []);

  const run = useCallback(async (action: "minimize" | "toggleMaximize" | "close") => {
    if (!isTauri()) {
      return;
    }
    try {
      const { appWindow } = await import("@tauri-apps/api/window");
      await appWindow[action]();
    } catch (err) {
      console.error(`Window ${action} failed`, err);
    }
  }, []);

  return { os, controls, maximized, run };
}

const NEXT_THEME: Record<ThemeChoice, ThemeChoice> = { system: "dark", dark: "light", light: "system" };
const THEME_LABEL: Record<ThemeChoice, string> = { system: "System", dark: "Dark", light: "Light" };

function ThemeButton() {
  const [choice, setChoice] = useTheme();
  const next = NEXT_THEME[choice];
  const label = `Theme: ${THEME_LABEL[choice]}. Switch to ${THEME_LABEL[next]}.`;
  return (
    <button className="chrome-button" type="button" aria-label={label} title={label} onClick={() => setChoice(next)}>
      <ThemeIcon choice={choice} />
    </button>
  );
}

/** How many devices the host is connected to right now, linking to the Devices view. */
function DeviceIndicator() {
  const { backend, devices, availableDevices, connectedDevices, activeDevice } = useHost();
  const count = connectedDevices.length;
  const overUsb = connectedDevices.filter((device) => device.route === "usb").length;
  // Tablets on the cable: saved ones that are attached but not connected, and new ones.
  const attached =
    availableDevices.length + devices.filter((device) => device.usb && device.state !== "connected").length;
  const trying = devices.some((device) => device.state === "connecting");
  const waiting = devices.some((device) => device.state === "waiting");
  const failed = devices.some((device) => device.state === "error");
  const streamingTo = activeDevice?.active.display ? activeDevice : null;

  let tone = "idle";
  let text = "No device connected";
  if (backend === "offline") {
    tone = "danger";
    text = "Host offline";
  } else if (count > 0) {
    tone = "ok";
    text = count === 1 ? connectedDevices[0].name : `${count} devices connected`;
    if (overUsb > 0) {
      text = count === 1 ? `${text} over USB` : `${text}, ${overUsb} over USB`;
    }
    if (streamingTo) {
      text = count === 1 ? `${text}, streaming` : `${text}, streaming to ${streamingTo.name}`;
    }
  } else if (trying) {
    tone = "busy";
    text = "Connecting";
  } else if (waiting) {
    tone = "warn";
    text = "Waiting for a tablet";
  } else if (failed) {
    tone = "danger";
    text = "Connection error";
  } else if (attached > 0) {
    tone = "warn";
    text = attached === 1 ? "1 tablet on USB, not connected" : `${attached} tablets on USB, not connected`;
  }

  return (
    <Link
      className="device-indicator"
      href="/"
      aria-label={`Devices: ${text}. ${count} of ${devices.length} connected${
        availableDevices.length > 0 ? `, ${availableDevices.length} detected and not added` : ""
      }. Open the Devices view.`}
      title="Open Devices"
    >
      <span className={`dot ${tone}`} aria-hidden="true" />
      <span className="indicator-text">{text}</span>
      <span className="indicator-count" aria-hidden="true">
        {count}/{devices.length}
        {availableDevices.length > 0 ? ` +${availableDevices.length}` : ""}
      </span>
    </Link>
  );
}

const glyph = {
  width: 10,
  height: 10,
  viewBox: "0 0 10 10",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1,
  "aria-hidden": true,
  focusable: false,
};

export default function TitleBar() {
  const { os, controls, maximized, run } = useWindowChrome();
  const mac = os === "macos";

  const brand = (
    <div className="titlebar-brand">
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img src="/mark.svg" alt="" width={20} height={20} />
      <span className="titlebar-title">
        UberDisplay <span>Host</span>
      </span>
    </div>
  );

  return (
    <header className="titlebar">
      <div className="titlebar-drag" data-tauri-drag-region="" />

      {mac && controls && (
        <div className="window-controls mac" role="group" aria-label="Window">
          <button className="close" type="button" aria-label="Close window" onClick={() => run("close")}>
            <svg {...glyph} width={7} height={7}>
              <path d="M2 2l6 6M8 2l-6 6" strokeWidth={1.5} />
            </svg>
          </button>
          <button className="minimize" type="button" aria-label="Minimise window" onClick={() => run("minimize")}>
            <svg {...glyph} width={7} height={7}>
              <path d="M1.5 5h7" strokeWidth={1.5} />
            </svg>
          </button>
          <button
            className="zoom"
            type="button"
            aria-label={maximized ? "Restore window" : "Zoom window"}
            onClick={() => run("toggleMaximize")}
          >
            <svg {...glyph} width={7} height={7}>
              <path d="M5 1.5v7M1.5 5h7" strokeWidth={1.5} />
            </svg>
          </button>
        </div>
      )}

      {brand}
      <div className="titlebar-spacer" />

      <div className="titlebar-tools">
        <DeviceIndicator />
        <ThemeButton />
      </div>

      {!mac && controls && (
        <div className="window-controls win" role="group" aria-label="Window">
          <button type="button" aria-label="Minimise window" title="Minimise" onClick={() => run("minimize")}>
            <svg {...glyph}>
              <path d="M0 5.5h10" />
            </svg>
          </button>
          <button
            type="button"
            aria-label={maximized ? "Restore window" : "Maximise window"}
            title={maximized ? "Restore" : "Maximise"}
            onClick={() => run("toggleMaximize")}
          >
            {maximized ? (
              <svg {...glyph}>
                <path d="M2.5 2.5v-2h7v7h-2M0.5 2.5h7v7h-7z" />
              </svg>
            ) : (
              <svg {...glyph}>
                <path d="M0.5 0.5h9v9h-9z" />
              </svg>
            )}
          </button>
          <button className="close" type="button" aria-label="Close window" title="Close" onClick={() => run("close")}>
            <svg {...glyph}>
              <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" />
            </svg>
          </button>
        </div>
      )}
    </header>
  );
}
