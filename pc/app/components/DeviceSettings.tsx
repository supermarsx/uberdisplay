"use client";

// The parts of a device's settings that follow the "default plus override" model: remote
// input, the pen, the display it drives, the stream size and encoder, and settings sync.
//
// A setting shows the value in effect. In a device's own settings a value that differs from
// following the default is marked and has a control that puts it back. The same editor is
// used on the Input view for the host defaults, where there is nothing to reset to.

import { useState, type ReactNode } from "react";
import { Check, Metric, Metrics, NumberField, Select, type SelectOption } from "./ui";
import {
  fallbackInputSettings,
  type DeviceView,
  type DisplayCaps,
  type DisplayInfo,
  type DisplayModeSetting,
  type InputOverrides,
  type InputSettings,
  type ScalingMode,
  type StreamOverrides,
  SCALING_HELP,
  SCALING_LABELS,
  usbModeText,
} from "../lib/types";
import { useHost } from "../lib/host";

const CODEC_NAMES: Record<number, string> = {
  1: "H.264",
  2: "H.265 (HEVC)",
  3: "AV1",
  4: "VP9",
  5: "H.266 (VVC)",
  6: "EVC",
  7: "LCEVC",
};
const HDR_NAMES = ["HDR10", "HLG", "HDR10+", "Dolby Vision"];

export const hdrNames = (mask: number): string[] => HDR_NAMES.filter((_, bit) => (mask & (1 << bit)) !== 0);
export const codecLabel = (id: number): string => CODEC_NAMES[id] ?? `Codec ${id}`;
const onOff = (value: boolean) => (value ? "on" : "off");

// ---- One setting ------------------------------------------------------------------------

function Row({
  children,
  overridden,
  defaultText,
  onReset,
  busy,
  hint,
}: {
  children: ReactNode;
  /** `undefined` on the defaults editor, where there is nothing to reset to. */
  overridden?: boolean;
  defaultText?: string;
  onReset?: () => void;
  busy?: boolean;
  hint?: ReactNode;
}) {
  return (
    <div className="setting-row">
      {children}
      {overridden === true && (
        <button className="button small quiet" type="button" disabled={busy} onClick={onReset}>
          Reset to default ({defaultText})
        </button>
      )}
      {overridden === false && <span className="field-hint">Follows the default ({defaultText}).</span>}
      {hint && <span className="field-hint">{hint}</span>}
    </div>
  );
}

function NumberInput({
  label,
  value,
  min,
  max,
  step,
  disabled,
  onCommit,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  disabled?: boolean;
  onCommit: (value: number) => void;
}) {
  return (
    <label className="setting-row">
      <span>{label}</span>
      <NumberField
        value={value}
        min={min}
        max={max}
        step={step ?? 1}
        disabled={disabled}
        onCommit={(next) => {
          if (next !== null) {
            onCommit(next);
          }
        }}
      />
    </label>
  );
}

// ---- Remote input and pen ---------------------------------------------------------------

type InputKey = keyof InputSettings;

const BARREL_LABELS: Record<string, string> = {
  barrel: "Barrel button",
  eraser: "Eraser",
  ignore: "Ignored",
};

/**
 * Edits remote input settings ("input") or pen settings ("pen").
 *
 * With `overrides` it edits one device: `values` are that device's effective settings,
 * `defaults` the host defaults, and `onChange` receives the device's new overrides. Without
 * `overrides` it edits the host defaults and `onChange` receives the changed fields.
 */
export function InputSettingsEditor({
  part,
  values,
  defaults,
  overrides,
  busy,
  onChange,
  onDefaultsChange,
}: {
  part: "input" | "pen";
  values: InputSettings;
  defaults?: InputSettings;
  overrides?: InputOverrides;
  busy?: boolean;
  onChange?: (overrides: InputOverrides) => void;
  onDefaultsChange?: (changes: Partial<InputSettings>) => void;
}) {
  const perDevice = overrides !== undefined;
  const base = defaults ?? fallbackInputSettings;

  const set = <K extends InputKey>(key: K, value: InputSettings[K]) => {
    if (perDevice) {
      onChange?.({ ...overrides, [key]: value });
    } else {
      onDefaultsChange?.({ [key]: value } as Partial<InputSettings>);
    }
  };
  const reset = (key: InputKey) => () => onChange?.({ ...overrides, [key]: null });
  const state = (key: InputKey, text: (value: never) => string) => ({
    overridden: perDevice ? overrides?.[key] != null : undefined,
    defaultText: text(base[key] as never),
    onReset: reset(key),
    busy,
  });
  const bool = (key: InputKey) => state(key, onOff as (value: never) => string);
  const num = (key: InputKey, unit = "") => state(key, ((value: number) => `${value}${unit}`) as (value: never) => string);

  const check = (key: InputKey, label: string, hint?: ReactNode) => (
    <Row {...bool(key)} hint={hint}>
      <Check label={label} checked={values[key] as boolean} disabled={busy} onChange={(checked) => set(key, checked as never)} />
    </Row>
  );

  if (part === "input") {
    return (
      <div className="setting-rows">
        {check(
          "enableInput",
          perDevice ? "Accept input from this device" : "Accept remote input",
          "The master switch. When it is off, nothing below is injected."
        )}
        {check("keyboard", "Keyboard")}
        {check("touch", "Touch")}
        {check("mouse", "Mouse / touchpad", "Pointer movement, buttons and scrolling from the device's Touchpad mode.")}
        <Row {...num("mouseSpeed", "×")}>
          <NumberInput
            label="Pointer speed (multiplier)"
            value={values.mouseSpeed}
            min={0.1}
            max={10}
            step={0.1}
            disabled={busy || !values.mouse}
            onCommit={(value) => set("mouseSpeed", Math.round(value * 100) / 100)}
          />
        </Row>
        {check(
          "mouseAcceleration",
          "Apply Windows pointer acceleration",
          "Off: the pointer moves by exactly the distance the device sends."
        )}
        <Row {...num("scrollSpeed", "×")}>
          <NumberInput
            label="Scroll speed (multiplier)"
            value={values.scrollSpeed}
            min={0.1}
            max={10}
            step={0.1}
            disabled={busy || !values.mouse}
            onCommit={(value) => set("scrollSpeed", Math.round(value * 100) / 100)}
          />
        </Row>
        {check("mouseSwapButtons", "Swap left and right buttons")}
      </div>
    );
  }

  return (
    <div className="setting-rows">
      {check("pen", "Pen", !values.enableInput ? "Has no effect while remote input is off." : undefined)}
      {check("penPressure", "Pressure", "Off: every stroke is reported at one fixed pressure.")}
      <Row {...num("penPressureCurve")} hint="1 is linear. Below 1 gives more pressure for a light touch, above 1 less.">
        <NumberInput
          label="Pressure curve"
          value={values.penPressureCurve}
          min={0.25}
          max={4}
          step={0.05}
          disabled={busy || !values.penPressure}
          onCommit={(value) => set("penPressureCurve", Math.round(value * 100) / 100)}
        />
      </Row>
      <Row {...num("penPressureMin", " %")}>
        <NumberInput
          label="Lowest pressure (%)"
          value={values.penPressureMin}
          min={0}
          max={100}
          disabled={busy || !values.penPressure}
          onCommit={(value) => set("penPressureMin", Math.round(value))}
        />
      </Row>
      <Row {...num("penPressureMax", " %")}>
        <NumberInput
          label="Highest pressure (%)"
          value={values.penPressureMax}
          min={0}
          max={100}
          disabled={busy || !values.penPressure}
          onCommit={(value) => set("penPressureMax", Math.round(value))}
        />
      </Row>
      {check("penTilt", "Tilt")}
      {check("penEraser", "Eraser end", "Off: the eraser end draws like the tip.")}
      <Row {...state("penBarrel", ((value: string) => BARREL_LABELS[value] ?? value) as (value: never) => string)}>
        <label className="setting-row">
          <span>Barrel button acts as</span>
          <Select
            value={values.penBarrel}
            disabled={busy}
            onChange={(next) => set("penBarrel", next)}
            options={[
              { value: "barrel", label: "Barrel button (right click in most apps)" },
              { value: "eraser", label: "Eraser" },
              { value: "ignore", label: "Ignored" },
            ]}
          />
        </label>
      </Row>
      {check(
        "palmRejection",
        "Palm rejection",
        perDevice
          ? "Touch from this device is ignored while its pen is in range."
          : "Touch from a device is ignored while that device's pen is in range."
      )}
      <Row {...num("palmLingerMs", " ms")} hint="How long touch stays ignored after the pen leaves. 0 to 5000.">
        <NumberInput
          label="Keep ignoring touch for (ms)"
          value={values.palmLingerMs}
          min={0}
          max={5000}
          step={50}
          disabled={busy || !values.palmRejection}
          onCommit={(value) => set("palmLingerMs", Math.round(value))}
        />
      </Row>
    </div>
  );
}

// ---- Device specifics -------------------------------------------------------------------

const routesText = (device: DeviceView): string => {
  const parts: string[] = [];
  if (device.routes?.usb ?? device.transport === "usb") {
    const attached = device.routes?.usbAttached;
    parts.push(
      `USB (${usbModeText(device.usbMode, device.usbModeResolved)}${attached === true ? ", attached" : attached === false ? ", not attached" : ""})`
    );
  }
  if (device.routes?.wifi ?? Boolean(device.address)) {
    parts.push(`Wi-Fi or Ethernet (${device.address}:${device.port})`);
  }
  return parts.length > 0 ? parts.join(" and ") : "None saved";
};

/** What is known about the device itself. Shown at the top of its settings. */
export function DeviceSpecifics({ device, stateLabel }: { device: DeviceView; stateLabel: string }) {
  const caps = device.displayCaps;
  const current = caps
    ? { width: caps.currentWidth, height: caps.currentHeight, hz: caps.currentHz }
    : device.screen
      ? { width: device.screen.width, height: device.screen.height, hz: device.refreshHz ?? device.screen.refreshHz }
      : null;
  return (
    <Metrics>
      <Metric label="Name" hint={device.reportedName && device.reportedName !== device.name ? `The device reports "${device.reportedName}"` : undefined}>
        {device.name}
      </Metric>
      <Metric label="Model">{device.model ?? "Not reported"}</Metric>
      <Metric label="Device ID" hint={`Host record ${device.id}`}>
        {device.deviceUid ?? "Not reported"}
      </Metric>
      <Metric label="Routes and USB mode">{routesText(device)}</Metric>
      <Metric label="State" hint={device.stateReason ?? undefined}>
        {stateLabel}
      </Metric>
      <Metric label="App version">{device.appVersion ?? "Not reported"}</Metric>
      <Metric label="Current resolution and refresh rate">
        {current ? `${current.width} × ${current.height}${current.hz ? ` at ${current.hz} Hz` : ""}` : "Not reported"}
      </Metric>
      <Metric
        label="Maximum resolution and refresh rate"
        hint={caps ? undefined : "Reported by app versions that send display capabilities."}
      >
        {caps && caps.maxWidth > 0 ? `${caps.maxWidth} × ${caps.maxHeight} at ${caps.maxHz} Hz` : "Not reported"}
      </Metric>
    </Metrics>
  );
}

/** Modes, HDR formats and decoder limits a device reported. */
export function DisplayCapsDetails({ caps }: { caps: DisplayCaps }) {
  const hdr = hdrNames(caps.hdrMask);
  return (
    <div className="stack">
      <p className="note">
        Density {caps.densityDpi > 0 ? `${caps.densityDpi} dpi` : "not reported"}. HDR:{" "}
        {hdr.length > 0 ? hdr.join(", ") : "none reported"}.
      </p>
      {caps.modes.length > 0 && (
        <ul className="mode-list" aria-label="Display modes">
          {caps.modes.map((mode, index) => (
            <li key={index} className="tag">
              {mode.width} × {mode.height} at {mode.refreshHz} Hz
            </li>
          ))}
        </ul>
      )}
      {caps.codecs.length > 0 ? (
        <ul className="mode-list" aria-label="Decoders">
          {caps.codecs.map((codec, index) => (
            <li key={index} className="tag">
              {codecLabel(codec.codecId)} {codec.hardware ? "hardware" : "software"} decoder: up to {codec.maxWidth} ×{" "}
              {codec.maxHeight}
              {codec.maxFpsAtMax > 0 ? ` at ${codec.maxFpsAtMax} fps` : ""}
            </li>
          ))}
        </ul>
      ) : (
        <p className="note">No decoder limits reported.</p>
      )}
    </div>
  );
}

// ---- Display and virtual display --------------------------------------------------------

const modeKey = (mode: { width: number; height: number; refreshHz: number }) => `${mode.width}x${mode.height}@${mode.refreshHz}`;

export function DisplaySection({
  device,
  displays,
  busy,
  save,
}: {
  device: DeviceView;
  displays: DisplayInfo[];
  busy: boolean;
  save: (displayId: string | null, mode: DisplayModeSetting | null, done: string) => void;
}) {
  const saved = device.displayMode ?? null;
  const caps = device.displayCaps ?? null;
  const [custom, setCustom] = useState<{ width: string; height: string; refreshHz: string } | null>(null);
  const displayId = device.targetDisplayId ?? null;
  const reported = caps
    ? `${caps.currentWidth} × ${caps.currentHeight} at ${caps.currentHz} Hz`
    : device.screen
      ? `${device.screen.width} × ${device.screen.height}`
      : "not reported yet";
  const modes = caps?.modes ?? [];
  const savedIsListed = saved !== null && modes.some((mode) => modeKey(mode) === modeKey(saved));
  const conflicts = device.displayConflicts ?? [];

  return (
    <div className="setting-rows">
      <Row
        overridden={displayId !== null}
        defaultText="the session's display"
        onReset={() => save(null, saved, "This device follows the session's display.")}
        busy={busy}
      >
        <label className="setting-row">
          <span>Display this device drives</span>
          <Select
            value={displayId ?? ""}
            disabled={busy}
            onChange={(next) => save(next || null, saved, "Display saved for this device.")}
            options={[
              { value: "", label: "The session's display" },
              ...(displayId && !displays.some((display) => display.id === displayId)
                ? [{ value: displayId, label: `${displayId} (not detected)` }]
                : []),
              ...displays.map((display) => ({
                value: display.id,
                label: `${display.name || display.id} (${display.width} × ${display.height} at ${display.refreshHz} Hz${
                  display.isVirtual ? ", virtual" : ""
                })`,
              })),
            ]}
          />
        </label>
      </Row>
      {conflicts.length > 0 && (
        <p className="note error">
          Also set for {conflicts.join(", ")}. Devices set to the same display show the same picture, and their touch and
          pen land on the same display. Choose a different display for one of them.
        </p>
      )}
      <Row
        overridden={saved !== null}
        defaultText={`what the device reports, ${reported}`}
        onReset={() => {
          setCustom(null);
          save(displayId, null, "The mode follows what the device reports.");
        }}
        busy={busy}
      >
        <label className="setting-row">
          <span>Mode</span>
          <Select
            value={custom ? "custom" : saved ? (savedIsListed ? modeKey(saved) : "custom") : ""}
            disabled={busy}
            onChange={(value) => {
              if (value === "") {
                setCustom(null);
                save(displayId, null, "The mode follows what the device reports.");
              } else if (value === "custom") {
                setCustom({
                  width: String(saved?.width ?? caps?.currentWidth ?? device.screen?.width ?? 1920),
                  height: String(saved?.height ?? caps?.currentHeight ?? device.screen?.height ?? 1080),
                  refreshHz: String(saved?.refreshHz ?? caps?.currentHz ?? 60),
                });
              } else {
                const mode = modes.find((candidate) => modeKey(candidate) === value);
                if (mode) {
                  setCustom(null);
                  save(displayId, mode, "Mode saved for this device.");
                }
              }
            }}
            options={[
              { value: "", label: `As the device reports (${reported})` },
              ...Array.from(new Map(modes.map((mode) => [modeKey(mode), mode])).values()).map((mode) => ({
                value: modeKey(mode),
                label: `${mode.width} × ${mode.height} at ${mode.refreshHz} Hz`,
              })),
              {
                value: "custom",
                label: saved && !savedIsListed && !custom ? `${saved.width} × ${saved.height} at ${saved.refreshHz} Hz` : "Other size",
              },
            ]}
          />
        </label>
      </Row>
      {custom && (
        <form
          className="setting-row"
          onSubmit={(event) => {
            event.preventDefault();
            const mode = {
              width: Math.round(Number(custom.width)),
              height: Math.round(Number(custom.height)),
              refreshHz: Math.round(Number(custom.refreshHz)) || 0,
            };
            if (!(mode.width >= 160 && mode.height >= 160)) {
              return;
            }
            setCustom(null);
            save(displayId, mode, "Mode saved for this device.");
          }}
        >
          {(["width", "height", "refreshHz"] as const).map((key) => (
            <label key={key} className="setting-row">
              <span>{key === "width" ? "Width" : key === "height" ? "Height" : "Refresh rate (Hz)"}</span>
              <input
                className="input"
                type="number"
                min={key === "refreshHz" ? 0 : 160}
                max={key === "refreshHz" ? 480 : 8192}
                value={custom[key]}
                onChange={(event) => setCustom({ ...custom, [key]: event.target.value })}
              />
            </label>
          ))}
          <button className="button small" type="submit" disabled={busy}>
            Save mode
          </button>
        </form>
      )}
      <p className="note">
        The saved display is the one captured when the stream goes to this device, and the one its touch and pen land
        on. The saved mode sets the size and frame rate of the stream to this device. This build does not change the
        mode of a Windows or virtual display from here, and it does not track how displays are arranged: set those in
        Windows display settings. The virtual display driver is asked for a number of displays, not for one display per
        device, so assign each device a display here after the displays exist.
      </p>
    </div>
  );
}

// ---- Stream size and encoder ------------------------------------------------------------

const ENCODER_LABELS: Record<string, string> = {
  auto: "Automatic",
  hardware: "Hardware",
  software: "Software",
};

const SIZE_SOURCES: Record<string, string> = {
  scaling: "from the display and the scaling mode",
  stream: "set here",
  displayMode: "from the display mode saved for this device",
  device: "what the device reports",
  default: "the built-in default; the device has not reported a size",
};

const COMMON_RATES = [30, 60, 90, 120, 144, 165, 240, 360];

/** The scaling modes, in the order they are offered. Fill and 1:1 say what they need. */
export const SCALING_OPTIONS: SelectOption<ScalingMode>[] = [
  { value: "fit", label: SCALING_LABELS.fit, description: SCALING_HELP.fit },
  { value: "fill", label: SCALING_LABELS.fill, description: `${SCALING_HELP.fill} Runs as Fit for now.` },
  { value: "oneToOne", label: SCALING_LABELS.oneToOne, description: `${SCALING_HELP.oneToOne} Runs as Fit for now.` },
  { value: "stretch", label: SCALING_LABELS.stretch, description: SCALING_HELP.stretch },
];

/**
 * How the display is fitted to one device's screen, with the result in words beside it.
 * Unset follows the host default (Fit unless changed in Display).
 */
export function ScalingSetting({
  device,
  busy,
  save,
}: {
  device: DeviceView;
  busy: boolean;
  save: (next: StreamOverrides, done: string) => void;
}) {
  const { status } = useHost();
  const overrides = device.streamOverrides ?? {};
  const effective = device.streamEffective;
  const hostMode = status.settings.scalingMode ?? "fit";
  const hostUpscale = status.settings.allowUpscale ?? false;
  const mode = overrides.scaling ?? hostMode;
  return (
    <>
      <Row
        overridden={overrides.scaling != null}
        defaultText={SCALING_LABELS[hostMode]}
        onReset={() => save({ ...overrides, scaling: null }, "Scaling follows the default.")}
        busy={busy}
        hint={SCALING_HELP[mode]}
      >
        <label className="setting-row">
          <span>Scaling</span>
          <Select<ScalingMode | "">
            value={overrides.scaling ?? ""}
            disabled={busy}
            onChange={(next) =>
              save({ ...overrides, scaling: next || null }, next ? "Scaling saved for this device." : "Scaling follows the default.")
            }
            options={[{ value: "", label: `Default (${SCALING_LABELS[hostMode]})` }, ...SCALING_OPTIONS]}
          />
        </label>
      </Row>
      <Row
        overridden={overrides.allowUpscale != null}
        defaultText={hostUpscale ? "On" : "Off"}
        onReset={() => save({ ...overrides, allowUpscale: null }, "Upscaling follows the default.")}
        busy={busy}
        hint="Off: a display smaller than the device's screen is sent at its own size and the device enlarges it."
      >
        <Check
          checked={overrides.allowUpscale ?? hostUpscale}
          disabled={busy}
          onChange={(allowUpscale) => save({ ...overrides, allowUpscale }, allowUpscale ? "This PC enlarges the picture for this device." : "The device enlarges the picture.")}
          label="Allow upscaling on this PC"
        />
      </Row>
      {effective?.sourceWidth && effective.sourceHeight ? (
        <p className="note">
          Source {effective.sourceWidth} × {effective.sourceHeight} → stream {effective.width} × {effective.height} (
          {SCALING_LABELS[effective.scalingEffective ?? "fit"].toLowerCase()})
          {effective.shown ? `. On the device: ${effective.shown.split(" -> ")[1]?.replace(/(\d)x(\d)/g, "$1 × $2") ?? ""}` : ""}.
        </p>
      ) : (
        <p className="note">The display this device shows is not known yet, so the result cannot be worked out.</p>
      )}
      {effective?.scalingNote && <p className="note">{effective.scalingNote}</p>}
      {effective?.sourceMissing && (
        <p className="note error">
          The display chosen for this device ({effective.sourceMissing}) is not attached. {effective.sourceDisplayId ?? "The primary display"} is
          shown instead.
        </p>
      )}
    </>
  );
}

const MAX_SOURCES: Record<string, string> = {
  display: "the highest refresh rate the device reported",
  decoder: "what the device's decoder is rated for at this size and codec",
  identity: "the refresh rate the device reported",
};

/**
 * The frame rate of the stream to one device. By default the device's reported maximum
 * bounds it: Automatic and the listed values stay at or below it. "Set the maximum frame
 * rate manually" allows any value up to 480, which is then used as it is.
 */
export function FrameRateSetting({
  device,
  defaultHz,
  busy,
  save,
}: {
  device: DeviceView;
  defaultHz: number;
  busy: boolean;
  save: (next: StreamOverrides, done: string) => void;
}) {
  const overrides = device.streamOverrides ?? {};
  const effective = device.streamEffective;
  const max = effective?.deviceMaxHz ?? null;
  const manual = overrides.manualMaxFps === true;
  const auto = !manual && overrides.refreshAuto === true;
  const modeRates = (device.displayCaps?.modes ?? []).map((mode) => mode.refreshHz);
  // With a report: the device's own rates and the common ones up to its maximum. Without:
  // the common ones.
  const rates = Array.from(new Set(max ? [...COMMON_RATES, ...modeRates, max].filter((hz) => hz > 0 && hz <= max) : COMMON_RATES)).sort(
    (a, b) => a - b
  );
  const saved = overrides.refreshCapHz ?? null;
  const value = manual ? "manual" : auto ? "auto" : saved != null ? String(saved) : "";
  const overridden = manual || auto || saved != null;
  const boundedDefault = max ? Math.min(defaultHz, max) : defaultHz;
  const rateOptions: SelectOption[] = [
    { value: "", label: `Default (${defaultHz} Hz${max && defaultHz > max ? `, limited to ${max} by the device` : ""})` },
    { value: "auto", label: `Automatic (${max ? `device maximum, ${max} Hz` : "device maximum once it is reported"})` },
    ...rates.map((hz) => ({ value: String(hz), label: `${hz} Hz` })),
    // A saved value that is not in the list stays visible.
    ...(saved != null && !manual && !rates.includes(saved)
      ? [{ value: String(saved), label: `${saved} Hz${max && saved > max ? ` (limited to ${max} by the device)` : ""}` }]
      : []),
    ...(manual ? [{ value: "manual", label: "Set manually" }] : []),
  ];

  return (
    <div className="setting-rows">
      <Row
        overridden={overridden}
        defaultText={`${boundedDefault} Hz`}
        onReset={() => save({ ...overrides, refreshCapHz: null, refreshAuto: null, manualMaxFps: null }, "The frame rate follows the default.")}
        busy={busy}
      >
        <label className="setting-row">
          <span>Frame rate</span>
          <Select
            value={value}
            disabled={busy || manual}
            onChange={(choice) => {
              if (choice === "") {
                save({ ...overrides, refreshCapHz: null, refreshAuto: null, manualMaxFps: null }, "The frame rate follows the default.");
              } else if (choice === "auto") {
                save({ ...overrides, refreshCapHz: null, refreshAuto: true, manualMaxFps: null }, "The frame rate follows the device's maximum.");
              } else {
                save({ ...overrides, refreshCapHz: Number(choice), refreshAuto: null, manualMaxFps: null }, "Frame rate saved for this device.");
              }
            }}
            options={rateOptions}
          />
        </label>
      </Row>
      <div className="setting-row">
        <Check
          label="Set the maximum frame rate manually"
          checked={manual}
          disabled={busy}
          onChange={(checked) =>
            checked
              ? save(
                  { ...overrides, refreshCapHz: saved ?? effective?.refreshCapHz ?? defaultHz, refreshAuto: null, manualMaxFps: true },
                  "The frame rate is set manually for this device."
                )
              : save({ ...overrides, manualMaxFps: null }, "The frame rate is bounded by the device again.")
          }
        />
        {manual && (
          <NumberInput
            label="Frames per second (1 to 480)"
            value={saved ?? defaultHz}
            min={1}
            max={480}
            disabled={busy}
            onCommit={(next) => save({ ...overrides, refreshCapHz: Math.round(next), manualMaxFps: true }, "Frame rate saved for this device.")}
          />
        )}
      </div>
      <p className="note">
        {max
          ? `Device maximum: ${max} Hz, ${MAX_SOURCES[effective?.deviceMaxSource ?? "display"] ?? "reported by the device"}.`
          : "This device has not reported a maximum frame rate, so the rate is not limited by it."}
        {effective?.fpsLimitedByDevice ? ` The ${effective.requestedFps} Hz asked for is limited to ${effective.refreshCapHz} by the device.` : ""}
        {manual && max && saved != null && saved > max
          ? ` Above the ${max} Hz this device reports; frames it cannot show are wasted.`
          : ""}{" "}
        The source display and the encoder can lower the rate further.
      </p>
    </div>
  );
}

export function StreamSizeSettings({
  device,
  busy,
  save,
}: {
  device: DeviceView;
  busy: boolean;
  save: (next: StreamOverrides, done: string) => void;
}) {
  const overrides = device.streamOverrides ?? {};
  const effective = device.streamEffective;
  const sized = overrides.width != null && overrides.height != null;
  const [size, setSize] = useState<{ width: string; height: string } | null>(null);
  const followed =
    device.displayMode != null
      ? `${device.displayMode.width} × ${device.displayMode.height}, the saved display mode`
      : "the device's size";

  return (
    <div className="setting-rows">
      <Row
        overridden={sized}
        defaultText={followed}
        onReset={() => {
          setSize(null);
          save({ ...overrides, width: null, height: null }, "The stream size follows the default.");
        }}
        busy={busy}
      >
        <form
          className="setting-row"
          onSubmit={(event) => {
            event.preventDefault();
            if (!size) {
              return;
            }
            const width = Math.round(Number(size.width));
            const height = Math.round(Number(size.height));
            if (!(width >= 160 && height >= 160)) {
              return;
            }
            setSize(null);
            save({ ...overrides, width, height }, "Stream size saved for this device.");
          }}
        >
          <span>Stream size</span>
          <input
            className="input"
            type="number"
            aria-label="Stream width"
            min={160}
            max={8192}
            placeholder={effective ? String(effective.width) : "Width"}
            value={size?.width ?? (sized ? String(overrides.width) : "")}
            disabled={busy}
            onChange={(event) =>
              setSize({ width: event.target.value, height: size?.height ?? (sized ? String(overrides.height) : "") })
            }
          />
          <span aria-hidden="true">×</span>
          <input
            className="input"
            type="number"
            aria-label="Stream height"
            min={160}
            max={8192}
            placeholder={effective ? String(effective.height) : "Height"}
            value={size?.height ?? (sized ? String(overrides.height) : "")}
            disabled={busy}
            onChange={(event) =>
              setSize({ width: size?.width ?? (sized ? String(overrides.width) : ""), height: event.target.value })
            }
          />
          {size && (
            <button className="button small" type="submit" disabled={busy}>
              Save size
            </button>
          )}
        </form>
      </Row>
      <ScalingSetting device={device} busy={busy} save={save} />
      <Row
        overridden={overrides.encoder != null}
        defaultText="Automatic"
        onReset={() => save({ ...overrides, encoder: null }, "The encoder choice follows the default.")}
        busy={busy}
        hint="Automatic uses a hardware encoder when one works and the software encoder otherwise."
      >
        <label className="setting-row">
          <span>Encoder</span>
          <Select
            value={overrides.encoder ?? ""}
            disabled={busy}
            onChange={(next) =>
              save({ ...overrides, encoder: next || null }, next ? "Encoder saved for this device." : "The encoder choice follows the default.")
            }
            options={[
              { value: "", label: "Automatic" },
              { value: "hardware", label: "Hardware only" },
              { value: "software", label: "Software only" },
            ]}
          />
        </label>
      </Row>
      {effective && (
        <p className="note">
          A stream to this device now would be {effective.width} × {effective.height} ({SIZE_SOURCES[effective.sizeSource] ?? effective.sizeSource}
          ), up to {effective.refreshCapHz} fps, {effective.codec}, quality {effective.quality}, encoder{" "}
          {(ENCODER_LABELS[effective.encoder] ?? effective.encoder).toLowerCase()}.
        </p>
      )}
      {(device.streamWarnings ?? []).map((warning) => (
        <p key={warning} className="note error">
          {warning}
        </p>
      ))}
    </div>
  );
}

// ---- Settings sync ----------------------------------------------------------------------

export function SyncModeSetting({
  device,
  busy,
  disabled,
  onChange,
}: {
  device: DeviceView;
  busy: boolean;
  disabled?: boolean;
  onChange: (mode: "shared" | "separate") => void;
}) {
  const mode = device.syncMode ?? "shared";
  const own = device.ownProfile;
  return (
    <div className="setting-rows">
      <Row overridden={mode !== "shared"} defaultText="shared" onReset={() => onChange("shared")} busy={busy}>
        <label className="setting-row">
          <span>Settings profile</span>
          <Select
            value={mode}
            disabled={busy || disabled}
            onChange={onChange}
            options={[
              { value: "shared", label: "Share settings with my other devices" },
              { value: "separate", label: "Keep this device's settings separate" },
            ]}
          />
        </label>
      </Row>
      <p className="note">
        {mode === "shared"
          ? "This device and every other device set to share use one settings profile. The newest one is copied to the others."
          : `This PC keeps this device's settings profile under the device's own id. It does not send the shared profile to this device and does not use this device's profile for the others. ${
              own
                ? `Stored: revision ${own.revision}, ${own.sizeBytes} bytes, saved ${new Date(own.storedAtMs).toLocaleString()}.`
                : "Nothing is stored for it yet."
            }`}
      </p>
    </div>
  );
}
