"use client";

// The parts of a device's settings that follow the "default plus override" model: remote
// input, the pen, the display it drives, the stream, and settings sync.
//
// Every setting is one `SettingRow`: label, a line of help, the control, and whether it
// follows the default or has a value of its own, with a control that puts it back. The same
// editors are used on the Input view for the host defaults, where there is nothing to reset.

import Link from "next/link";
import { useState, type ReactNode } from "react";
import { Metric, Metrics, NumberField, Segmented, Select, Switch, type SelectOption } from "./ui";
import { SettingNote, SettingRow, SettingRows } from "./SettingRow";
import {
  fallbackInputSettings,
  type DeviceView,
  type DisplayCaps,
  type DisplayInfo,
  type DisplayModeSetting,
  type HostSettings,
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
const onOff = (value: boolean) => (value ? "On" : "Off");

/** An on/off control for a row: the row's label names it, the text beside it says the state. */
export function Toggle({
  label,
  checked,
  disabled,
  title,
  onChange,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  title?: string;
  onChange: (checked: boolean) => void;
}) {
  return (
    <Switch
      checked={checked}
      disabled={disabled}
      title={title}
      onChange={onChange}
      label={
        <>
          <span className="sr-only">{label}: </span>
          {onOff(checked)}
        </>
      }
    />
  );
}

// ---- Remote input and pen ---------------------------------------------------------------

type InputKey = keyof InputSettings;

/** Which input settings each section of a device's page holds. */
export const INPUT_SECTION_KEYS: Record<"input" | "pen", InputKey[]> = {
  input: ["enableInput", "keyboard", "touch", "mouse", "mouseSpeed", "mouseAcceleration", "scrollSpeed", "mouseSwapButtons"],
  pen: [
    "pen",
    "penPressure",
    "penPressureCurve",
    "penPressureMin",
    "penPressureMax",
    "penTilt",
    "penEraser",
    "penBarrel",
    "palmRejection",
    "palmLingerMs",
  ],
};

/** How many of `keys` a device has a value of its own for. */
export const countInputOverrides = (overrides: InputOverrides | undefined, keys: InputKey[]): number =>
  keys.filter((key) => overrides?.[key] != null).length;

/** The overrides with `keys` put back to following the default. */
export const withoutInputOverrides = (overrides: InputOverrides | undefined, keys: InputKey[]): InputOverrides => ({
  ...(overrides ?? {}),
  ...Object.fromEntries(keys.map((key) => [key, null])),
});

const BARREL_LABELS: Record<string, string> = {
  barrel: "Barrel button",
  eraser: "Eraser",
  ignore: "Ignored",
};

/**
 * Edits one group of remote input settings.
 *
 * With `overrides` it edits one device: `values` are that device's effective settings,
 * `defaults` the host defaults, and `onChange` receives the device's new overrides. Without
 * `overrides` it edits the host defaults and `onDefaultsChange` receives the changed fields.
 */
/** The pressure curve presets: name and exponent. */
export const PRESSURE_PRESETS: Array<[string, number]> = [
  ["Soft", 0.6],
  ["Linear", 1],
  ["Firm", 1.6],
];

/**
 * The pressure the PC is given for each pressure of the pen: `min + (max - min) * p^curve`,
 * in percent, drawn as a small graph.
 */
export function PressureCurve({ curve, min, max }: { curve: number; min: number; max: number }) {
  const size = 120;
  const points = Array.from({ length: 33 }, (_, index) => {
    const pressure = index / 32;
    const out = (min + (max - min) * Math.pow(pressure, curve)) / 100;
    return `${(pressure * size).toFixed(1)},${(size - out * size).toFixed(1)}`;
  }).join(" ");
  return (
    <figure className="pressure-curve">
      <svg viewBox={`-1 -1 ${size + 2} ${size + 2}`} width={size} height={size} role="img" aria-label={`Pressure curve ${curve}, from ${min} to ${max} percent`}>
        <rect x="0" y="0" width={size} height={size} className="pressure-frame" />
        <line x1="0" y1={size} x2={size} y2="0" className="pressure-linear" />
        <polyline points={points} className="pressure-line" />
      </svg>
      <figcaption>Pen pressure (across) to the pressure Windows gets (up). The dashed line is linear.</figcaption>
    </figure>
  );
}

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
  const state = (key: InputKey, text: (value: never) => string) => ({
    overridden: perDevice ? overrides?.[key] != null : undefined,
    defaultText: text(base[key] as never),
    onReset: () => onChange?.({ ...overrides, [key]: null }),
    busy,
  });
  const bool = (key: InputKey) => state(key, onOff as (value: never) => string);
  const num = (key: InputKey, unit = "") => state(key, ((value: number) => `${value}${unit}`) as (value: never) => string);

  const toggle = (key: InputKey, label: string, help?: string, disabled?: boolean) => (
    <SettingRow label={label} help={help} {...bool(key)}>
      <Toggle label={label} checked={values[key] as boolean} disabled={busy || disabled} onChange={(checked) => set(key, checked as never)} />
    </SettingRow>
  );
  const number = (
    key: InputKey,
    label: string,
    help: string | undefined,
    range: { min: number; max: number; step?: number; unit?: string; disabled?: boolean }
  ) => (
    <SettingRow label={label} help={help} {...num(key, range.unit ?? "")}>
      <NumberField
        aria-label={label}
        value={values[key] as number}
        min={range.min}
        max={range.max}
        step={range.step ?? 1}
        disabled={busy || range.disabled}
        onCommit={(next) => {
          if (next !== null) {
            set(key, next as never);
          }
        }}
      />
    </SettingRow>
  );

  if (part === "input") {
    return (
      <SettingRows>
        {toggle(
          "enableInput",
          perDevice ? "Accept input from this device" : "Accept remote input",
          "The master switch. When it is off, nothing below is injected."
        )}
        {toggle("keyboard", "Keyboard", "Key presses from the device's keyboard and macro pad.")}
        {toggle("touch", "Touch", "Finger touches on the picture.")}
        {toggle("mouse", "Mouse and touchpad", "Pointer movement, buttons and scrolling from the device's Touchpad mode.")}
        {number("mouseSpeed", "Pointer speed", "Multiplier for pointer movement, 0.1 to 10.", {
          min: 0.1,
          max: 10,
          step: 0.1,
          unit: "×",
          disabled: !values.mouse,
        })}
        {toggle("mouseAcceleration", "Windows pointer acceleration", "Off: the pointer moves by exactly the distance the device sends.")}
        {number("scrollSpeed", "Scroll speed", "Multiplier for scrolling, 0.1 to 10.", {
          min: 0.1,
          max: 10,
          step: 0.1,
          unit: "×",
          disabled: !values.mouse,
        })}
        {toggle("mouseSwapButtons", "Swap left and right buttons", "For left-handed use of the device's touchpad buttons.")}
      </SettingRows>
    );
  }

  return (
    <SettingRows>
      {toggle("pen", "Pen", !values.enableInput ? "Has no effect while remote input is off." : "Pen input from the device is passed to Windows.")}
      {toggle("penPressure", "Pressure", "Off: every stroke is reported at one fixed pressure.")}
      <SettingRow
        label="Pressure curve"
        help="1 is linear. Below 1 gives more pressure for a light touch, above 1 less."
        {...num("penPressureCurve")}
        below={<PressureCurve curve={values.penPressureCurve} min={values.penPressureMin} max={values.penPressureMax} />}
      >
        <Segmented<string>
          name={perDevice ? "pressure-preset-device" : "pressure-preset"}
          value={PRESSURE_PRESETS.find(([, curve]) => Math.abs(curve - values.penPressureCurve) < 0.001)?.[0] ?? ""}
          options={PRESSURE_PRESETS.map(([name]) => ({ value: name, label: name }))}
          disabled={busy || !values.penPressure}
          onChange={(name) => set("penPressureCurve", (PRESSURE_PRESETS.find(([preset]) => preset === name)?.[1] ?? 1) as never)}
        />
        <NumberField
          aria-label="Pressure curve"
          value={values.penPressureCurve}
          min={0.25}
          max={4}
          step={0.05}
          disabled={busy || !values.penPressure}
          onCommit={(next) => {
            if (next !== null) {
              set("penPressureCurve", next as never);
            }
          }}
        />
      </SettingRow>
      {number("penPressureMin", "Lowest pressure", "The pressure reported for the lightest touch, in percent.", {
        min: 0,
        max: 100,
        unit: " %",
        disabled: !values.penPressure,
      })}
      {number("penPressureMax", "Highest pressure", "The pressure reported for the hardest press, in percent.", {
        min: 1,
        max: 100,
        unit: " %",
        disabled: !values.penPressure,
      })}
      {toggle("penTilt", "Tilt", "The angle of the pen is passed on.")}
      {toggle("penEraser", "Eraser end", "Off: the eraser end draws like the tip.")}
      <SettingRow
        label="Barrel button acts as"
        help="What the button on the side of the pen does."
        {...state("penBarrel", ((value: string) => BARREL_LABELS[value] ?? value) as (value: never) => string)}
      >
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
      </SettingRow>
      {toggle(
        "palmRejection",
        "Palm rejection",
        perDevice ? "Touch from this device is ignored while its pen is in range." : "Touch from a device is ignored while that device's pen is in range."
      )}
      {number("palmLingerMs", "Keep ignoring touch for", "How long touch stays ignored after the pen leaves, 0 to 5000 ms.", {
        min: 0,
        max: 5000,
        step: 50,
        unit: " ms",
        disabled: !values.palmRejection,
      })}
    </SettingRows>
  );
}

// ---- Device specifics -------------------------------------------------------------------

export const routesText = (device: DeviceView): string => {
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
      <Metric label="Maximum resolution and refresh rate" hint={caps ? undefined : "Reported by app versions that send display capabilities."}>
        {caps && caps.maxWidth > 0 ? `${caps.maxWidth} × ${caps.maxHeight} at ${caps.maxHz} Hz` : "Not reported"}
      </Metric>
      <Metric label="Last seen">{device.state === "connected" ? "Now" : device.lastSeen ?? "Never connected"}</Metric>
      {device.stats && (
        <Metric label="Link" hint={`${device.stats.keyEvents} key, ${device.stats.touchPackets} touch, ${device.stats.penPackets} pen packets`}>
          {device.stats.framesAcked} frames acked
          {device.stats.reconnects > 0 ? `, ${device.stats.reconnects} reconnects` : ""}
        </Metric>
      )}
    </Metrics>
  );
}

/** Modes, HDR formats and decoder limits a device reported. */
export function DisplayCapsDetails({ caps }: { caps: DisplayCaps }) {
  const hdr = hdrNames(caps.hdrMask);
  return (
    <div className="stack">
      <p className="note">
        Density {caps.densityDpi > 0 ? `${caps.densityDpi} dpi` : "not reported"}. HDR: {hdr.length > 0 ? hdr.join(", ") : "none reported"}.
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
              {codecLabel(codec.codecId)} {codec.hardware ? "hardware" : "software"} decoder: up to {codec.maxWidth} × {codec.maxHeight}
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

type SaveDisplay = (displayId: string | null, mode: DisplayModeSetting | null, done: string) => void;

/** The display a device shows, as a plain list. The Stream section's screen picker sets the same value with previews. */
export function DisplayChoiceRow({
  device,
  displays,
  busy,
  save,
}: {
  device: DeviceView;
  displays: DisplayInfo[];
  busy: boolean;
  save: SaveDisplay;
}) {
  const saved = device.displayMode ?? null;
  const displayId = device.targetDisplayId ?? null;
  const conflicts = device.displayConflicts ?? [];
  return (
    <SettingRow
      label="Display this device shows"
      help="The display that is captured for this device, and the one its touch and pen land on."
      overridden={displayId !== null}
      defaultText="the session's display"
      onReset={() => save(null, saved, "This device follows the session's display.")}
      busy={busy}
      keywords="screen monitor"
      below={
        conflicts.length > 0 ? (
          <p className="note error">
            Also set for {conflicts.join(", ")}. Devices set to the same display show the same picture, and their touch and pen land on
            the same display. Choose a different display for one of them.
          </p>
        ) : undefined
      }
    >
      <Select
        value={displayId ?? ""}
        disabled={busy}
        onChange={(next) => save(next || null, saved, "Display saved for this device.")}
        options={[
          { value: "", label: "The session's display" },
          ...(displayId && !displays.some((display) => display.id === displayId) ? [{ value: displayId, label: `${displayId} (not detected)` }] : []),
          ...displays.map((display) => ({
            value: display.id,
            label: `${display.name || display.id} (${display.width} × ${display.height} at ${display.refreshHz} Hz${display.isVirtual ? ", virtual" : ""})`,
            disabled: display.width === 0 || display.height === 0,
            description: display.width === 0 || display.height === 0 ? "Inactive" : undefined,
          })),
        ]}
      />
    </SettingRow>
  );
}

/** The mode saved for a device's display: one it reported, or a size typed in. */
export function DisplayModeRow({ device, busy, save }: { device: DeviceView; busy: boolean; save: SaveDisplay }) {
  const saved = device.displayMode ?? null;
  const caps = device.displayCaps ?? null;
  const displayId = device.targetDisplayId ?? null;
  const [custom, setCustom] = useState<{ width: number; height: number; refreshHz: number } | null>(null);
  const reported = caps
    ? `${caps.currentWidth} × ${caps.currentHeight} at ${caps.currentHz} Hz`
    : device.screen
      ? `${device.screen.width} × ${device.screen.height}`
      : "not reported yet";
  const modes = caps?.modes ?? [];
  const savedIsListed = saved !== null && modes.some((mode) => modeKey(mode) === modeKey(saved));
  return (
    <SettingRow
      label="Display mode"
      help="Sets the size and frame rate of the stream to this device when no stream size is set."
      overridden={saved !== null}
      defaultText={`as the device reports, ${reported}`}
      onReset={() => {
        setCustom(null);
        save(displayId, null, "The mode follows what the device reports.");
      }}
      busy={busy}
      keywords="resolution refresh rate"
      below={
        custom ? (
          <form
            className="srow-inline"
            onSubmit={(event) => {
              event.preventDefault();
              setCustom(null);
              save(displayId, custom, "Mode saved for this device.");
            }}
          >
            <label>
              <span>Width</span>
              <NumberField aria-label="Mode width" value={custom.width} min={160} max={8192} onCommit={(next) => next !== null && setCustom({ ...custom, width: next })} />
            </label>
            <label>
              <span>Height</span>
              <NumberField aria-label="Mode height" value={custom.height} min={160} max={8192} onCommit={(next) => next !== null && setCustom({ ...custom, height: next })} />
            </label>
            <label>
              <span>Refresh rate (Hz, 0 for none)</span>
              <NumberField aria-label="Mode refresh rate" value={custom.refreshHz} min={0} max={480} onCommit={(next) => next !== null && setCustom({ ...custom, refreshHz: next })} />
            </label>
            <button className="button small" type="submit" disabled={busy}>
              Save mode
            </button>
            <button className="button small quiet" type="button" onClick={() => setCustom(null)}>
              Cancel
            </button>
          </form>
        ) : undefined
      }
    >
      <Select
        value={custom ? "custom" : saved ? (savedIsListed ? modeKey(saved) : "custom") : ""}
        disabled={busy}
        onChange={(value) => {
          if (value === "") {
            setCustom(null);
            save(displayId, null, "The mode follows what the device reports.");
          } else if (value === "custom") {
            setCustom({
              width: saved?.width ?? caps?.currentWidth ?? device.screen?.width ?? 1920,
              height: saved?.height ?? caps?.currentHeight ?? device.screen?.height ?? 1080,
              refreshHz: saved?.refreshHz ?? caps?.currentHz ?? 60,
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
    </SettingRow>
  );
}

// ---- Stream -----------------------------------------------------------------------------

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

type SaveStream = (next: StreamOverrides, done: string) => void;
type StreamProps = { device: DeviceView; busy: boolean; save: SaveStream };

/**
 * How the display is fitted to one device's screen, with the result in words below it.
 * Unset follows the host default (Fit unless changed in Display).
 */
export function ScalingSetting({ device, busy, save }: StreamProps) {
  const { status } = useHost();
  const overrides = device.streamOverrides ?? {};
  const effective = device.streamEffective;
  const hostMode = status.settings.scalingMode ?? "fit";
  const hostUpscale = status.settings.allowUpscale ?? false;
  const mode = overrides.scaling ?? hostMode;
  return (
    <>
      <SettingRow
        label="Scaling"
        help={SCALING_HELP[mode]}
        overridden={overrides.scaling != null}
        defaultText={SCALING_LABELS[hostMode]}
        onReset={() => save({ ...overrides, scaling: null }, "Scaling follows the default.")}
        busy={busy}
        keywords="fit fill stretch proportions"
        below={
          <>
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
          </>
        }
      >
        <Select<ScalingMode | "">
          value={overrides.scaling ?? ""}
          disabled={busy}
          onChange={(next) => save({ ...overrides, scaling: next || null }, next ? "Scaling saved for this device." : "Scaling follows the default.")}
          options={[{ value: "", label: `Default (${SCALING_LABELS[hostMode]})` }, ...SCALING_OPTIONS]}
        />
      </SettingRow>
      <SettingRow
        label="Upscaling on this PC"
        help="Off: a display smaller than the device's screen is sent at its own size and the device enlarges it."
        overridden={overrides.allowUpscale != null}
        defaultText={hostUpscale ? "On" : "Off"}
        onReset={() => save({ ...overrides, allowUpscale: null }, "Upscaling follows the default.")}
        busy={busy}
      >
        <Toggle
          label="Upscaling on this PC"
          checked={overrides.allowUpscale ?? hostUpscale}
          disabled={busy}
          onChange={(allowUpscale) => save({ ...overrides, allowUpscale }, allowUpscale ? "This PC enlarges the picture for this device." : "The device enlarges the picture.")}
        />
      </SettingRow>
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
export function FrameRateSetting({ device, defaultHz, busy, save }: StreamProps & { defaultHz: number }) {
  const overrides = device.streamOverrides ?? {};
  const effective = device.streamEffective;
  const max = effective?.deviceMaxHz ?? null;
  const manual = overrides.manualMaxFps === true;
  const auto = !manual && overrides.refreshAuto === true;
  const modeRates = (device.displayCaps?.modes ?? []).map((mode) => mode.refreshHz);
  // With a report: the device's own rates and the common ones up to its maximum. Without:
  // the common ones.
  const rates = Array.from(new Set(max ? [...COMMON_RATES, ...modeRates, max].filter((hz) => hz > 0 && hz <= max) : COMMON_RATES)).sort((a, b) => a - b);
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
  const reset = () => save({ ...overrides, refreshCapHz: null, refreshAuto: null, manualMaxFps: null }, "The frame rate follows the default.");

  return (
    <>
      <SettingRow
        label="Frame rate"
        help={
          max
            ? `Device maximum: ${max} Hz, ${MAX_SOURCES[effective?.deviceMaxSource ?? "display"] ?? "reported by the device"}.`
            : "This device has not reported a maximum frame rate, so the rate is not limited by it."
        }
        overridden={overridden}
        defaultText={`${boundedDefault} Hz`}
        onReset={reset}
        busy={busy}
        keywords="fps refresh hz"
        below={
          effective?.fpsLimitedByDevice || (manual && max && saved != null && saved > max) ? (
            <p className="note">
              {effective?.fpsLimitedByDevice ? `The ${effective.requestedFps} Hz asked for is limited to ${effective.refreshCapHz} by the device. ` : ""}
              {manual && max && saved != null && saved > max ? `Above the ${max} Hz this device reports; frames it cannot show are wasted.` : ""}
            </p>
          ) : undefined
        }
      >
        <Select
          value={value}
          disabled={busy || manual}
          onChange={(choice) => {
            if (choice === "") {
              reset();
            } else if (choice === "auto") {
              save({ ...overrides, refreshCapHz: null, refreshAuto: true, manualMaxFps: null }, "The frame rate follows the device's maximum.");
            } else {
              save({ ...overrides, refreshCapHz: Number(choice), refreshAuto: null, manualMaxFps: null }, "Frame rate saved for this device.");
            }
          }}
          options={rateOptions}
        />
      </SettingRow>
      <SettingRow
        label="Set the maximum frame rate manually"
        help="Allows any rate from 1 to 480, used as it is even above what the device reports."
        overridden={manual}
        defaultText="Off"
        onReset={() => save({ ...overrides, manualMaxFps: null }, "The frame rate is bounded by the device again.")}
        busy={busy}
        keywords="fps"
      >
        <Toggle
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
          <NumberField
            aria-label="Frames per second"
            value={saved ?? defaultHz}
            min={1}
            max={480}
            disabled={busy}
            onCommit={(next) => next !== null && save({ ...overrides, refreshCapHz: Math.round(next), manualMaxFps: true }, "Frame rate saved for this device.")}
          />
        )}
      </SettingRow>
    </>
  );
}

/** The size of the encoded picture for one device. Both sides are set, or neither. */
export function StreamSizeSetting({ device, busy, save }: StreamProps) {
  const overrides = device.streamOverrides ?? {};
  const effective = device.streamEffective;
  const sized = overrides.width != null && overrides.height != null;
  const [draft, setDraft] = useState<{ width: number | null; height: number | null } | null>(null);
  const width = draft ? draft.width : sized ? overrides.width ?? null : null;
  const height = draft ? draft.height : sized ? overrides.height ?? null : null;
  const followed = device.displayMode != null ? `${device.displayMode.width} × ${device.displayMode.height}, the saved display mode` : "from the display and the scaling mode";
  const commit = (next: { width: number | null; height: number | null }) => {
    if (next.width !== null && next.height !== null) {
      setDraft(null);
      save({ ...overrides, width: next.width, height: next.height }, "Stream size saved for this device.");
    } else if (next.width === null && next.height === null) {
      setDraft(null);
      if (sized) {
        save({ ...overrides, width: null, height: null }, "The stream size follows the default.");
      }
    } else {
      // One side is still missing: nothing is saved until both are there.
      setDraft(next);
    }
  };
  return (
    <SettingRow
      label="Stream size"
      help="Empty: worked out from the display and the scaling mode. A size set here is used as it is."
      overridden={sized}
      defaultText={followed}
      onReset={() => {
        setDraft(null);
        save({ ...overrides, width: null, height: null }, "The stream size follows the default.");
      }}
      busy={busy}
      keywords="resolution width height"
      below={draft && (draft.width === null) !== (draft.height === null) ? <p className="note">Enter both the width and the height. Nothing is saved until both are set.</p> : undefined}
    >
      <NumberField
        aria-label="Stream width"
        value={width}
        min={160}
        max={8192}
        disabled={busy}
        placeholder={effective ? String(effective.width) : "Width"}
        onCommit={(next) => commit({ width: next, height })}
      />
      <span aria-hidden="true">×</span>
      <NumberField
        aria-label="Stream height"
        value={height}
        min={160}
        max={8192}
        disabled={busy}
        placeholder={effective ? String(effective.height) : "Height"}
        onCommit={(next) => commit({ width, height: next })}
      />
    </SettingRow>
  );
}

const STREAM_CODECS = ["H.264 High", "H.265 HEVC", "H.266", "AV1"];

/** Codec, quality and keyframe spacing for one device, each over the host default. */
/** A codec setting in words: "Automatic (best available)" or the codec's name. */
export const codecText = (codec: string | null | undefined): string =>
  !codec || /^(auto|automatic)$/i.test(codec.trim()) ? "Automatic (best available)" : codec;

export function StreamCodecSettings({ device, defaults, busy, save }: StreamProps & { defaults: HostSettings }) {
  const overrides = device.streamOverrides ?? {};
  const numberRow = (key: "quality" | "keyframeInterval", label: string, help: string, min: number, max: number) => (
    <SettingRow
      label={label}
      help={help}
      overridden={overrides[key] != null}
      defaultText={String(defaults[key])}
      onReset={() => save({ ...overrides, [key]: null }, "Back to the default.")}
      busy={busy}
    >
      <NumberField
        aria-label={label}
        value={overrides[key] ?? null}
        min={min}
        max={max}
        disabled={busy}
        placeholder={`Default (${defaults[key]})`}
        onCommit={(next) => save({ ...overrides, [key]: next }, next === null ? "Back to the default." : "Saved for this device.")}
      />
    </SettingRow>
  );
  return (
    <>
      <SettingRow
        label="Codec"
        help="The video format the stream is encoded in."
        overridden={overrides.codec != null}
        defaultText={codecText(defaults.codec)}
        onReset={() => save({ ...overrides, codec: null }, "Back to the default.")}
        busy={busy}
        keywords="h264 h265 hevc av1 video encoder"
      >
        <Select
          value={overrides.codec ?? ""}
          disabled={busy}
          onChange={(next) => save({ ...overrides, codec: next || null }, next ? "Saved for this device." : "Back to the default.")}
          options={[
            { value: "", label: `Default (${codecText(defaults.codec)})` },
            { value: "Automatic", label: "Automatic (best available)", description: "The best codec both this PC and the device support." },
            ...STREAM_CODECS.map((codec) => ({ value: codec, label: codec })),
          ]}
        />
      </SettingRow>
      {numberRow("quality", "Quality", "10 to 100. Higher sends more data for a cleaner picture.", 10, 100)}
      {numberRow("keyframeInterval", "Keyframe interval", "Frames between full pictures. Shorter recovers faster from a lost frame and costs more data.", 0, 65535)}
    </>
  );
}

/** Hardware or software encoding for one device. */
export function EncoderSetting({ device, busy, save }: StreamProps) {
  const overrides = device.streamOverrides ?? {};
  return (
    <SettingRow
      label="Encoder"
      help="Automatic uses a hardware encoder when one works and the software encoder otherwise."
      overridden={overrides.encoder != null}
      defaultText="Automatic"
      onReset={() => save({ ...overrides, encoder: null }, "The encoder choice follows the default.")}
      busy={busy}
      keywords="hardware software gpu"
    >
      <Select
        value={overrides.encoder ?? ""}
        disabled={busy}
        onChange={(next) => save({ ...overrides, encoder: next || null }, next ? "Encoder saved for this device." : "The encoder choice follows the default.")}
        options={[
          { value: "", label: "Automatic" },
          { value: "hardware", label: "Hardware only" },
          { value: "software", label: "Software only" },
        ]}
      />
    </SettingRow>
  );
}

/** What a stream to the device would be now, and where it exceeds what the device reports. */
export function StreamSummary({ device }: { device: DeviceView }) {
  const effective = device.streamEffective;
  return (
    <>
      {effective && (
        <SettingNote>
          A stream to this device now would be {effective.width} × {effective.height} ({SIZE_SOURCES[effective.sizeSource] ?? effective.sizeSource}), up
          to {effective.refreshCapHz} fps, {effective.codec}, quality {effective.quality}, encoder {(ENCODER_LABELS[effective.encoder] ?? effective.encoder).toLowerCase()}.
          The source display and the encoder can lower the frame rate further. Changes apply the next time a stream to this device is started. The
          defaults for all devices are under <Link href="/display">Display &amp; codec</Link>.
        </SettingNote>
      )}
      {(device.streamWarnings ?? []).map((warning) => (
        <p key={warning} className="note error">
          {warning}
        </p>
      ))}
    </>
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
    <SettingRow
      label="Settings profile"
      help={
        mode === "shared"
          ? "This device and every other device set to share use one settings profile. The newest one is copied to the others."
          : "This PC keeps this device's settings profile under the device's own id and does not share it."
      }
      overridden={mode !== "shared"}
      defaultText="Shared"
      onReset={() => onChange("shared")}
      busy={busy}
      below={
        mode === "separate" ? (
          <p className="note">
            {own
              ? `Stored for this device: revision ${own.revision}, ${own.sizeBytes} bytes, saved ${new Date(own.storedAtMs).toLocaleString()}.`
              : "Nothing is stored for this device yet."}
          </p>
        ) : undefined
      }
    >
      <Select
        value={mode}
        disabled={busy || disabled}
        onChange={onChange}
        options={[
          { value: "shared", label: "Share settings with my other devices" },
          { value: "separate", label: "Keep this device's settings separate" },
        ]}
      />
    </SettingRow>
  );
}

/** A heading inside a section, hidden while the page is filtered. */
export function SubHeading({ children }: { children: ReactNode }) {
  return <SettingNote>{<span className="subhead">{children}</span>}</SettingNote>;
}
