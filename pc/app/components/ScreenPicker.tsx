"use client";

// Chooses the display a device shows, with a small live picture of each one.
//
// The pictures are asked for one display at a time, about once a second, and only while
// the picker is on screen and the window is visible; when it is closed or hidden nothing is
// captured. They are shown in this window only and are not stored or sent anywhere.

import { ActionIcon } from "./ActionIcons";
import { useCallback, useEffect, useRef, useState } from "react";
import { useHost } from "../lib/host";
import { invoke, toIpcError } from "../lib/tauri";
import type { DeviceView, DisplayLayout } from "../lib/types";
import { DisabledReason, InlineError } from "./Failure";
import { useToast } from "./Toast";
import { Loading } from "./ui";

/** The id a device's display is set to when it shows the test pattern (`display_layout.rs`). */
export const TEST_PATTERN_ID = "test-pattern";

type Thumbnail = { displayId: string; dataUrl: string; width: number; height: number };
type Preview = { picture?: Thumbnail; failed?: string };

const shortId = (id: string) => id.replace(/^\\\\\.\\/, "");
const usable = (display: DisplayLayout) => display.active && display.width > 0 && display.height > 0;

/** Live pictures of `displays` while `running`; stops asking as soon as it is not. */
function usePreviews(displays: DisplayLayout[], running: boolean): Record<string, Preview> {
  const [previews, setPreviews] = useState<Record<string, Preview>>({});
  const ids = displays.filter(usable).map((display) => display.id).join("|");
  useEffect(() => {
    if (!running || ids === "") {
      return;
    }
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const round = async () => {
      for (const id of ids.split("|")) {
        if (stopped || document.hidden) {
          break;
        }
        try {
          const picture = await invoke<Thumbnail>("display_thumbnail", { displayId: id, width: 320 });
          if (!stopped && picture) {
            setPreviews((current) => ({ ...current, [id]: { picture } }));
          }
        } catch (err) {
          if (!stopped) {
            // The last picture stays; the reason is shown under it.
            setPreviews((current) => ({ ...current, [id]: { picture: current[id]?.picture, failed: toIpcError(err).message } }));
          }
        }
      }
      if (!stopped) {
        timer = setTimeout(round, 900);
      }
    };
    void round();
    return () => {
      stopped = true;
      if (timer) {
        clearTimeout(timer);
      }
    };
  }, [ids, running]);
  return previews;
}

/** Whether an element is on screen and the window is visible. */
function useOnScreen<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [inView, setInView] = useState(false);
  const [shown, setShown] = useState(true);
  useEffect(() => {
    const update = () => setShown(!document.hidden);
    update();
    document.addEventListener("visibilitychange", update);
    return () => document.removeEventListener("visibilitychange", update);
  }, []);
  useEffect(() => {
    const element = ref.current;
    if (!element || typeof IntersectionObserver === "undefined") {
      setInView(true);
      return;
    }
    const observer = new IntersectionObserver((entries) => setInView(entries.some((entry) => entry.isIntersecting)));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return { ref, visible: inView && shown };
}

/** The drawn stand-in for the test pattern: colour bars with a moving-frame mark. */
function TestPatternSwatch() {
  const bars = ["#c9c9c9", "#c9c400", "#00c4c4", "#00c400", "#c400c4", "#c40000", "#0000c4"];
  return (
    <svg className="screen-thumb" viewBox="0 0 160 90" role="img" aria-label="Test pattern">
      {bars.map((colour, index) => (
        <rect key={colour} x={(160 / bars.length) * index} y="0" width={160 / bars.length + 0.5} height="64" fill={colour} />
      ))}
      <rect x="0" y="64" width="160" height="26" fill="#161412" />
      <rect x="8" y="70" width="14" height="14" fill="none" stroke="#c9a45c" strokeWidth="2" />
      <rect x="30" y="75" width="60" height="4" fill="#c9a45c" />
    </svg>
  );
}

function Picture({ display, preview }: { display: DisplayLayout; preview?: Preview }) {
  const ratio = `${display.width} / ${display.height}`;
  if (preview?.picture) {
    return (
      // eslint-disable-next-line @next/next/no-img-element
      <img className="screen-thumb" style={{ aspectRatio: ratio }} src={preview.picture.dataUrl} alt={`What ${shortId(display.id)} shows now`} draggable={false} />
    );
  }
  return (
    <div className="screen-thumb placeholder" style={{ aspectRatio: ratio }}>
      {preview?.failed ? <span>No preview: {preview.failed}</span> : <Loading>Preview</Loading>}
    </div>
  );
}

/** The displays drawn where they sit on the desktop. */
function Arrangement({
  displays,
  previews,
  selected,
  onPick,
  disabled,
}: {
  displays: DisplayLayout[];
  previews: Record<string, Preview>;
  selected: string | null;
  onPick: (id: string) => void;
  disabled: boolean;
}) {
  const shown = displays.filter(usable);
  if (shown.length < 2) {
    return null;
  }
  const left = Math.min(...shown.map((display) => display.left));
  const top = Math.min(...shown.map((display) => display.top));
  const width = Math.max(...shown.map((display) => display.left + display.width)) - left;
  const height = Math.max(...shown.map((display) => display.top + display.height)) - top;
  const percent = (value: number, of: number) => `${(value / of) * 100}%`;
  return (
    <div className="screen-arrangement" aria-label="How the displays are arranged">
      <div className="screen-arrangement-box" style={{ aspectRatio: `${width} / ${height}` }}>
        {shown.map((display) => {
          const number = displays.indexOf(display) + 1;
          return (
            <button
              key={display.id}
              type="button"
              className={`screen-arrangement-item${selected === display.id ? " selected" : ""}`}
              style={{
                left: percent(display.left - left, width),
                top: percent(display.top - top, height),
                width: percent(display.width, width),
                height: percent(display.height, height),
                backgroundImage: previews[display.id]?.picture ? `url(${previews[display.id]?.picture?.dataUrl})` : undefined,
              }}
              aria-pressed={selected === display.id}
              aria-label={`Display ${number}, ${shortId(display.id)}`}
              disabled={disabled}
              onClick={() => onPick(display.id)}
            >
              <span>{number}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

export default function ScreenPicker({
  device,
  busy,
  onPick,
}: {
  device: DeviceView;
  busy: boolean;
  /** `null` follows the session's display. */
  onPick: (displayId: string | null, done: string) => void;
}) {
  const host = useHost();
  const toast = useToast();
  const [displays, setDisplays] = useState<DisplayLayout[] | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [identifying, setIdentifying] = useState(false);
  const { ref, visible } = useOnScreen<HTMLDivElement>();

  const load = useCallback(async () => {
    try {
      setDisplays((await invoke<DisplayLayout[]>("display_layout")) ?? []);
      setError(null);
    } catch (err) {
      setError(err);
    }
  }, []);
  // The list follows displays being attached and removed while the picker is on screen.
  useEffect(() => {
    if (!visible) {
      return;
    }
    void load();
    const timer = setInterval(() => void load(), 4000);
    return () => clearInterval(timer);
  }, [visible, load]);

  const list = displays ?? [];
  const previews = usePreviews(list, visible);
  const selected = device.targetDisplayId ?? null;
  const missing = selected !== null && selected !== TEST_PATTERN_ID && displays !== null && !list.some((display) => display.id === selected && usable(display));
  const usedBy = (id: string) => host.devices.filter((other) => other.id !== device.id && other.targetDisplayId === id).map((other) => other.name);

  const identify = async () => {
    if (identifying) {
      return;
    }
    setIdentifying(true);
    try {
      await invoke<number>("identify_displays");
    } catch (err) {
      const failure = toIpcError(err);
      toast(`${failure.message}${failure.hint ? ` ${failure.hint}` : ""}`, "error", { error: failure, what: "Labelling the displays" });
    } finally {
      // The labels stay for about two and a half seconds.
      setTimeout(() => setIdentifying(false), 2600);
    }
  };

  return (
    <div className="screen-picker" ref={ref}>
      {error !== null && <InlineError what="The displays of this PC could not be listed." error={error} onRetry={() => void load()} stale={displays !== null} />}
      {displays === null && error === null && <Loading>Reading the displays</Loading>}
      {missing && (
        <p className="note error">
          The display chosen for this device ({shortId(selected ?? "")}) is not attached. Another display is shown until it is back; choose
          one below to change it for good.
        </p>
      )}
      {displays !== null && (
        <>
          <ul className="screen-list">
            <li>
              <button
                type="button"
                className={`screen-card${selected === null ? " selected" : ""}`}
                aria-pressed={selected === null}
                disabled={busy}
                onClick={() => onPick(null, "This device follows the session's display.")}
              >
                <div className="screen-thumb placeholder follow" style={{ aspectRatio: "16 / 9" }}>
                  <span>Follows the session</span>
                </div>
                <span className="screen-name">The session&apos;s display</span>
                <span className="screen-facts">Default. The display chosen on the Session view, or the primary display.</span>
              </button>
            </li>
            {list.filter(usable).map((display) => {
              const others = usedBy(display.id);
              const number = list.indexOf(display) + 1;
              return (
                <li key={display.id}>
                  <button
                    type="button"
                    className={`screen-card${selected === display.id ? " selected" : ""}`}
                    aria-pressed={selected === display.id}
                    disabled={busy}
                    onClick={() => onPick(display.id, `${shortId(display.id)} saved for this device.`)}
                  >
                    <Picture display={display} preview={previews[display.id]} />
                    <span className="screen-name">
                      {number}. {display.name || shortId(display.id)}
                      {display.primary && <span className="tag on">Primary</span>}
                      {display.isVirtual && <span className="tag">Virtual</span>}
                    </span>
                    <span className="screen-facts">
                      {shortId(display.id)} · {display.width} × {display.height} at {display.refreshHz} Hz · at {display.left}, {display.top}
                      {display.rotation ? ` · turned ${display.rotation}°` : ""}
                    </span>
                    <span className="screen-facts">{others.length > 0 ? `Also used by ${others.join(", ")}` : "Not used by another device"}</span>
                  </button>
                </li>
              );
            })}
            <li>
              <button
                type="button"
                className={`screen-card${selected === TEST_PATTERN_ID ? " selected" : ""}`}
                aria-pressed={selected === TEST_PATTERN_ID}
                disabled={busy}
                onClick={() => onPick(TEST_PATTERN_ID, "This device is sent the test pattern.")}
              >
                <TestPatternSwatch />
                <span className="screen-name">Test pattern</span>
                <span className="screen-facts">A moving pattern made by the host instead of a display. Shows whether the stream itself works.</span>
              </button>
            </li>
          </ul>

          {list.some((display) => !usable(display)) && (
            <ul className="screen-inactive" aria-label="Inactive displays">
              {list
                .filter((display) => !usable(display))
                .map((display) => (
                  <li key={display.id}>
                    <span>
                      {list.indexOf(display) + 1}. {display.name || shortId(display.id)} ({shortId(display.id)})
                    </span>
                    <span className="tag">Inactive</span>
                    <span className="screen-facts">Not part of the desktop, so it cannot be chosen. Turn it on in Windows display settings.</span>
                  </li>
                ))}
            </ul>
          )}

          <Arrangement
            displays={list}
            previews={previews}
            selected={selected}
            disabled={busy}
            onPick={(id) => onPick(id, `${shortId(id)} saved for this device.`)}
          />

          <div className="actions">
            <DisabledReason reason={list.some(usable) ? null : "No display is attached."}>
              <button className="button small" type="button" disabled={identifying || !list.some(usable)} onClick={identify}>
                <ActionIcon action="identify" />
                {identifying ? "Labels are showing" : "Identify"}
              </button>
            </DisabledReason>
            <span className="note">
              Identify shows each display&apos;s number on it for a moment. Previews are taken about once a second while this picker is on
              screen, and stay on this PC.
            </span>
          </div>
        </>
      )}
    </div>
  );
}
