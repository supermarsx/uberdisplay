"use client";

// Devices: every saved device, its connection, and what it is doing right now.
//
// The data is the host's own device list (`list_devices` and the `devices-changed` event;
// shapes in pc/src-tauri/src/devices.rs). Nothing is kept or invented here. Several devices
// can be connected at once and all of them can send keyboard, touch and pen input, but the
// display streams to one device at a time: the active one.

import Link from "next/link";
import { useCallback, useEffect, useRef, useState } from "react";
import ConnectionFields, { useUsbDevices } from "./components/ConnectionFields";
import {
  DeviceSpecifics,
  DisplayCapsDetails,
  DisplaySection,
  FrameRateSetting,
  InputSettingsEditor,
  StreamSizeSettings,
  SyncModeSetting,
} from "./components/DeviceSettings";
import { useToast } from "./components/Toast";
import { NetworkDeviceCard, offeredNetworkDevices, useNetworkStatus } from "./components/NetworkDevices";
import { openPairDialog } from "./lib/discovery";
import { Hourglass, Card, Check, EmptyState, Field, FieldGroup, Loading, Metric, PageHeader, Select, type SelectOption, Status, type Tone } from "./components/ui";
import { useHost, useLingering } from "./lib/host";
import { describeError, invoke } from "./lib/tauri";
import {
  defaultConnectParams,
  fallbackUsbModes,
  USB_MODE_LABELS,
  usbModeText,
  type ConnectParams,
  type DeviceView,
  type DisplayInfo,
  type HostSettings,
  fallbackInputSettings,
  type InputOverrides,
  type InputPermissions,
  type ProfileSummary,
  type StreamOverrides,
  type UsbModeInfo,
  type UsbPresence,
  type UsbStatus,
} from "./lib/types";

const STATE: Record<DeviceView["state"], { tone: Tone; label: string }> = {
  connected: { tone: "ok", label: "Connected" },
  connecting: { tone: "busy", label: "Connecting" },
  waiting: { tone: "warn", label: "Waiting for device" },
  offline: { tone: "idle", label: "Offline" },
  error: { tone: "danger", label: "Error" },
};

/** Why a device is waiting or in error, in plain words. */
const reasonOf = (device: DeviceView): string | null => {
  if (device.state !== "waiting" && device.state !== "error") {
    return null;
  }
  switch (device.stateReasonCode) {
    case "rejected":
      return "The device refused this PC. Approve this PC on the device.";
    case "notListening":
      return "Open a session screen on the device.";
    case "usbModeUnavailable":
      return device.stateReason ?? "No USB mode is available for this device.";
    default:
      return device.stateReason ?? null;
  }
};

const USB_MODE_SHORT = USB_MODE_LABELS;

/** The route in use or the one a connect would take; older hosts only say `transport`. */
const routeOf = (device: DeviceView): "usb" | "wifi" | null =>
  device.route !== undefined ? device.route ?? null : device.transport === "usb" ? "usb" : device.address ? "wifi" : null;

const endpointOf = (device: DeviceView): string => {
  const route = routeOf(device);
  if (route === "usb") {
    return `USB (${usbModeText(device.usbMode, device.usbModeResolved)}), ${device.adbSerial || "the only attached device"}, port ${device.port}`;
  }
  if (route === "wifi") {
    return `Wi-Fi or Ethernet, ${device.address}:${device.port}`;
  }
  return device.preferredRoute === "usb" ? "USB only, no USB connection known" : "Wi-Fi or Ethernet, no address saved";
};

/** What USB detection says about a cable, as a tone and a few words. */
const USB_STATE: Record<string, { tone: Tone; label: string }> = {
  ready: { tone: "ok", label: "Ready" },
  checking: { tone: "busy", label: "Checking the device" },
  unauthorized: { tone: "warn", label: "USB debugging not allowed yet" },
  offline: { tone: "warn", label: "Not answering" },
  noPermissions: { tone: "danger", label: "No USB permission" },
  notReady: { tone: "warn", label: "Not ready" },
  appNotInstalled: { tone: "warn", label: "App not installed" },
  appNotRunning: { tone: "warn", label: "App not running" },
  notListening: { tone: "warn", label: "Not listening" },
};

const usbStateOf = (usb: UsbPresence) => USB_STATE[usb.status] ?? { tone: "idle" as Tone, label: usb.status };

/** adb can reach the device, so a connect can at least be tried. */
const usbDialable = (usb: UsbPresence) => usb.adbState === "device";

/** Opens the app on the device over adb. Shown only when the app is installed and not running. */
function OpenAppButton({ usb }: { usb: UsbPresence }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  if (usb.status !== "appNotRunning") {
    return null;
  }
  return (
    <button
      className="button small"
      type="button"
      disabled={busy}
      onClick={async () => {
        setBusy(true);
        try {
          await invoke("open_device_app", { serial: usb.serial });
          toast("Asked the device to open UberDisplay.", "success");
        } catch (err) {
          toast(describeError(err, "Unable to open the app on the device."), "error");
        } finally {
          setBusy(false);
        }
      }}
    >
      {busy && <Hourglass size={16} gold={false} />}{" "}
      {busy ? "Opening" : "Open the app on the device"}
    </button>
  );
}

/** The USB modes as choices. A mode that cannot be used right now stays a choice: it may become usable later. */
function usbModeOptions(modes: UsbModeInfo[]): SelectOption[] {
  return modes.map((mode) => ({
    value: mode.mode,
    label: `${mode.label}${mode.available ? "" : " (not available now)"}`,
    description: mode.note || undefined,
  }));
}

// ---- A device's own stream settings -----------------------------------------------------

const STREAM_CODECS = ["H.264 High", "H.265 HEVC", "H.266", "AV1"];

type StreamNumberKey = "quality" | "refreshCapHz" | "keyframeInterval";

const STREAM_NUMBERS: Array<{ key: StreamNumberKey; label: string; min: number; max: number }> = [
  { key: "quality", label: "Quality (10 to 100)", min: 10, max: 100 },
  { key: "keyframeInterval", label: "Keyframe interval (frames)", min: 0, max: 65535 },
];

/**
 * Codec, quality, frame rate cap and keyframe interval for one device. Each shows the host
 * default until it is overridden here, and can be reset to it.
 */
function StreamSettings({
  device,
  defaults,
  busy,
  save,
}: {
  device: DeviceView;
  defaults: HostSettings;
  busy: boolean;
  save: (next: StreamOverrides, done: string) => void;
}) {
  const overrides = device.streamOverrides ?? {};
  const [drafts, setDrafts] = useState<Partial<Record<StreamNumberKey, string>>>({});

  const commit = (key: StreamNumberKey, min: number, max: number) => {
    const draft = drafts[key];
    if (draft === undefined) {
      return;
    }
    setDrafts((current) => ({ ...current, [key]: undefined }));
    const value = draft.trim() === "" ? null : Math.min(max, Math.max(min, Math.round(Number(draft))));
    if (value !== null && Number.isNaN(value)) {
      return;
    }
    if (value !== (overrides[key] ?? null)) {
      save({ ...overrides, [key]: value }, value === null ? "Back to the default." : "Saved for this device.");
    }
  };

  return (
    <div className="stack">
      <div className="form-grid">
        <Field
          label="Video encoder (codec)"
          hint={overrides.codec ? "Set for this device." : "Follows the default under Display & codec."}
        >
          <Select
            value={overrides.codec ?? ""}
            disabled={busy}
            onChange={(next) => save({ ...overrides, codec: next || null }, next ? "Saved for this device." : "Back to the default.")}
            options={[
              { value: "", label: `Default (${defaults.codec})` },
              ...STREAM_CODECS.map((codec) => ({ value: codec as string, label: codec as string })),
            ]}
          />
        </Field>
        {STREAM_NUMBERS.map(({ key, label, min, max }) => {
          const overridden = overrides[key] != null;
          return (
            <Field
              key={key}
              label={label}
              hint={
                overridden ? (
                  <button
                    className="button small quiet"
                    type="button"
                    disabled={busy}
                    onClick={() => save({ ...overrides, [key]: null }, "Back to the default.")}
                  >
                    Reset to default ({defaults[key]})
                  </button>
                ) : (
                  "Follows the default."
                )
              }
            >
              <input
                className="input"
                type="number"
                min={min}
                max={max}
                disabled={busy}
                placeholder={`Default (${defaults[key]})`}
                value={drafts[key] ?? (overridden ? String(overrides[key]) : "")}
                onChange={(event) => setDrafts((current) => ({ ...current, [key]: event.target.value }))}
                onBlur={() => commit(key, min, max)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    commit(key, min, max);
                  }
                }}
              />
            </Field>
          );
        })}
      </div>
      <p className="note">
        Empty fields follow the defaults for all devices under <Link href="/display">Display &amp; codec</Link>. These
        apply the next time a stream to this device is started.
      </p>
    </div>
  );
}

// ---- One detected device that is not added yet ------------------------------------------

function AvailableCard({ device, usbStatus, leaving }: { device: DeviceView; usbStatus: UsbStatus | null; leaving: boolean }) {
  const host = useHost();
  const toast = useToast();
  const usb = device.usb as UsbPresence;
  const modes = usbStatus?.modes ?? fallbackUsbModes;
  const [busy, setBusy] = useState<string | null>(null);
  const [port, setPort] = useState(String(usb.devicePort));
  const [mode, setMode] = useState<string>("");
  const [autoConnect, setAutoConnect] = useState(true);
  const state = usbStateOf(usb);
  const defaultMode = usbStatus?.settings.defaultMode ?? "auto";
  const chosenMode = mode || defaultMode;
  const modeUsable = modes.find((entry) => entry.mode === chosenMode)?.available ?? true;

  const portNumber = Number(port);
  const portValid = Number.isInteger(portNumber) && portNumber >= 1 && portNumber <= 65535;

  /** The host checks "is the app listening" on this port, so tell it when the port changes. */
  const commitPort = async () => {
    if (!portValid || portNumber === usb.devicePort) {
      return;
    }
    try {
      await invoke("set_usb_device_port", { serial: usb.serial, port: portNumber });
      host.refreshDevices();
    } catch (err) {
      toast(describeError(err, "Unable to set the device port."), "error");
    }
  };

  const add = async (andConnect: boolean) => {
    setBusy(andConnect ? "connect" : "add");
    try {
      const list = await invoke<DeviceView[]>(andConnect ? "connect_usb_device" : "add_usb_device", {
        serial: usb.serial,
        options: {
          devicePort: portValid ? portNumber : null,
          usbMode: mode || null,
          autoConnect,
        },
      });
      host.setDevices(list ?? []);
      toast(andConnect ? `Added and connected ${device.name}.` : `Added ${device.name}.`, "success");
    } catch (err) {
      // The device is saved even when the first connect fails; the list shows it with the reason.
      toast(describeError(err, andConnect ? `Unable to connect to ${device.name}.` : `Unable to add ${device.name}.`), "error");
      host.refreshDevices();
    } finally {
      setBusy(null);
      host.refreshAvailable();
    }
  };

  return (
    <li className={`device available${leaving ? " leaving" : ""}`}>
      <div className="device-head">
        <div className="device-name">
          <h3>{device.name}</h3>
          <span className="tag">USB</span>
          <span className="device-serial">{usb.serial}</span>
          <span key={state.label} className="status changes">
            <span className={`dot ${state.tone}`} aria-hidden="true" />
            <span>{state.label}</span>
          </span>
          {usb.message && <p className="note device-reason">{usb.message}</p>}
          <OpenAppButton usb={usb} />
          {!modeUsable && (
            <p className="note device-reason">
              {modes.find((entry) => entry.mode === chosenMode)?.note ?? "This USB mode is not available now."}
            </p>
          )}
        </div>
        <div className="actions">
          <button className="button small" type="button" disabled={busy !== null || leaving} onClick={() => add(false)}>
            {busy === "add" && <Hourglass size={16} gold={false} />}{" "}
            {busy === "add" ? "Adding" : "Add"}
          </button>
          <button
            className="button small primary"
            type="button"
            disabled={busy !== null || leaving || !usbDialable(usb) || !modeUsable || !portValid}
            title={
              !usbDialable(usb)
                ? usb.message ?? "The device is not ready over USB yet."
                : !modeUsable
                  ? "This USB mode is not available now. Choose Automatic or another mode."
                  : undefined
            }
            onClick={() => add(true)}
          >
            {busy === "connect" && <Hourglass size={16} gold={false} />}{" "}
            {busy === "connect" ? "Connecting" : "Add and connect"}
          </button>
        </div>
      </div>
      <details className="disclosure">
        <summary>Options before adding</summary>
        <div className="disclosure-body">
          <div className="inline-fields">
            <label className="field narrow">
              <span className="field-label">Device port</span>
              <input
                className="input"
                type="number"
                min={1}
                max={65535}
                value={port}
                aria-invalid={!portValid}
                onChange={(event) => setPort(event.target.value)}
                onBlur={commitPort}
              />
              <span className="field-hint">1445 unless changed on the device.</span>
            </label>
            <label className="field">
              <span className="field-label">USB mode</span>
              <Select
                aria-label="USB mode"
                value={mode}
                onChange={setMode}
                options={[
                  { value: "", label: `Host default (${USB_MODE_SHORT[defaultMode]})` },
                  { value: "auto", label: "Automatic" },
                  ...usbModeOptions(modes),
                ]}
              />
            </label>
            <Check label="Connect automatically from now on" checked={autoConnect} onChange={setAutoConnect} />
          </div>
        </div>
      </details>
    </li>
  );
}

const inputNames = (permissions: InputPermissions): string[] =>
  permissions.enableInput
    ? ([
        permissions.keyboard ? "keyboard" : null,
        permissions.touch ? "touch" : null,
        permissions.pen ? "pen" : null,
      ].filter(Boolean) as string[])
    : [];

const PROFILE_STATUS: Record<string, string> = {
  unsupported: "Not supported by this device's app",
  idle: "Not synced yet",
  disabled: "Sync is off for this device",
  deviceDisabled: "Sync is switched off on the device",
  receiving: "Receiving the device's profile",
  sending: "Sending the profile to the device",
  requested: "Asked the device for its profile",
  inSync: "In sync",
  rejected: "The device rejected the profile",
};

const toParams = (device: DeviceView): ConnectParams => ({
  ...defaultConnectParams,
  transport: device.transport === "usb" ? "usb" : "wifi",
  host: device.address ?? "",
  port: device.port || 1445,
  usbSerial: device.adbSerial ?? "",
});

// ---- One device -------------------------------------------------------------------------

function DeviceCard({
  device,
  displays,
  streamingTo,
  leaving,
  paired,
}: {
  device: DeviceView;
  displays: DisplayInfo[];
  streamingTo: DeviceView | null;
  leaving?: boolean;
  /** Paired with this PC by QR code. */
  paired?: boolean;
}) {
  const host = useHost();
  const usbModes = host.available?.usb.modes ?? fallbackUsbModes;
  const hostDefaultMode = host.available?.usb.settings.defaultMode ?? "auto";
  const { setDevices, inputStatus, status } = host;
  const toast = useToast();
  const usb = useUsbDevices();
  const [busy, setBusy] = useState<string | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(device.name);
  const [endpoint, setEndpoint] = useState<ConnectParams>(() => toParams(device));
  const [endpointDirty, setEndpointDirty] = useState(false);

  // Follow the saved endpoint until the user starts editing it.
  useEffect(() => {
    if (!endpointDirty) {
      setEndpoint(toParams(device));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [device.transport, device.address, device.port, device.adbSerial, endpointDirty]);

  /** Runs a device command that resolves to the fresh list. Returns whether it worked. */
  const run = async (
    action: string,
    command: string,
    args: Record<string, unknown>,
    done: string | null,
    failed: string
  ): Promise<boolean> => {
    setBusy(action);
    try {
      const list = await invoke<DeviceView[]>(command, { deviceId: device.id, ...args });
      setDevices(list ?? []);
      if (done) {
        toast(done, "success");
      }
      return true;
    } catch (err) {
      toast(describeError(err, failed), "error");
      console.error(err);
      host.refreshDevices();
      return false;
    } finally {
      setBusy(null);
    }
  };

  const connected = device.state === "connected";
  const trying = device.state === "connecting" || device.state === "waiting";
  const streamingHere = connected && device.active.display;
  const state = STATE[device.state] ?? STATE.offline;
  const reason = reasonOf(device);
  const effective = inputNames(device.effectivePermissions);
  const hostSwitches = inputStatus?.settings;
  const syncSupported = device.capabilities.profileSync;
  const canDial = routeOf(device) !== null;
  const cable = device.usb ?? null;

  const handleRename = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!name.trim()) {
      toast("Device name is required.", "error");
      return;
    }
    if (await run("rename", "rename_device", { name: name.trim() }, "Device renamed.", "Unable to rename the device.")) {
      setRenaming(false);
    }
  };

  const saveInput = (overrides: InputOverrides) =>
    run("permissions", "set_device_input_overrides", { overrides }, null, "Unable to save this device's input settings.");
  const inputSettings = device.inputSettings ?? fallbackInputSettings;
  const inputDefaults = hostSwitches ?? fallbackInputSettings;

  const handleEndpointSave = async (event: React.FormEvent) => {
    event.preventDefault();
    const overUsb = endpoint.transport === "usb";
    const saved = await run(
      "endpoint",
      "set_device_endpoint",
      {
        transport: overUsb ? "usb" : "tcp",
        address: overUsb ? null : endpoint.host.trim(),
        port: endpoint.port,
        adbSerial: overUsb ? endpoint.usbSerial : null,
      },
      connected ? "Connection details saved. They apply the next time this device connects." : "Connection details saved.",
      "Unable to save the connection details."
    );
    if (saved) {
      setEndpointDirty(false);
    }
  };

  /** Makes this the active device, sends it a video session, and starts the stream. */
  const handleStreamHere = async () => {
    setBusy("stream");
    try {
      // The host works out the size: this device's stream size, else its saved display mode,
      // else the size the device reports.
      const started = await invoke<{ codecName: string; width: number; height: number }>("stream_to_device", {
        deviceId: device.id,
      });
      host.refreshDevices();
      toast(`Streaming to ${device.name} at ${started.width} × ${started.height}, ${started.codecName}.`, "success");
    } catch (err) {
      toast(describeError(err, `Unable to start the stream to ${device.name}.`), "error");
      console.error(err);
      host.refreshDevices();
    } finally {
      setBusy(null);
    }
  };

  const handleStopStream = async () => {
    setBusy("stream");
    try {
      await host.stopSession();
      toast("Stream stopped. The device stays connected.", "success");
    } catch (err) {
      toast(describeError(err, "Unable to stop the stream."), "error");
      console.error(err);
    } finally {
      setBusy(null);
    }
  };

  return (
    <li className={`device${connected ? " live" : ""}${leaving ? " leaving" : ""}`}>
      <div className="device-head">
        <div className="device-name">
          {renaming ? (
            <form className="rename" onSubmit={handleRename}>
              <input
                className="input"
                aria-label={`New name for ${device.name}`}
                value={name}
                onChange={(event) => setName(event.target.value)}
                autoFocus
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    setRenaming(false);
                    setName(device.name);
                  }
                }}
              />
              <button className="button small" type="submit" disabled={busy === "rename"}>
                Save
              </button>
              <button
                className="button small quiet"
                type="button"
                onClick={() => {
                  setRenaming(false);
                  setName(device.name);
                }}
              >
                Cancel
              </button>
            </form>
          ) : (
            <>
              <h3>{device.name}</h3>
              <button
                className="button small quiet"
                type="button"
                aria-label={`Rename ${device.name}`}
                onClick={() => {
                  setName(device.name);
                  setRenaming(true);
                }}
              >
                Rename
              </button>
            </>
          )}
          <span key={state.label} className="status changes">
            <span className={`dot ${state.tone}`} aria-hidden="true" />
            <span>{state.label}</span>
          </span>
          {connected && routeOf(device) === "usb" && <span className="tag on">USB</span>}
          {connected && routeOf(device) === "wifi" && <span className="tag on">Wi-Fi</span>}
          {!connected && cable && (
            <span key={cable.status} className="tag changes" title={cable.message ?? undefined}>
              On USB: {usbStateOf(cable).label.toLowerCase()}
            </span>
          )}
          {paired && (
            <span className="tag" title="Paired with this PC by QR code">
              Paired
            </span>
          )}
          {streamingHere && <span className="tag on">Streaming here</span>}
          {device.isActive && !streamingHere && <span className="tag">Active device</span>}
          {reason && <p className={`note device-reason${device.state === "error" ? " error" : ""}`}>{reason}</p>}
          {!connected && !reason && cable?.message && <p className="note device-reason">{cable.message}</p>}
          {!connected && cable && <OpenAppButton usb={cable} />}
          {device.namePendingPush && (
            <p className="note device-reason">The new name has not reached the device yet.</p>
          )}
          {connected && device.reportsIdentity && !device.capabilities.setName && (
            <p className="note device-reason">
              Names set here stay on this PC. Update the device app to rename the device from here.
            </p>
          )}
        </div>
        <div className="actions">
          {connected && !streamingHere && (
            <button
              className="button small primary"
              type="button"
              disabled={busy !== null}
              title={
                streamingTo
                  ? `The display streams to one device at a time. This moves it from ${streamingTo.name}.`
                  : undefined
              }
              onClick={handleStreamHere}
            >
              {busy === "stream" && <Hourglass size={16} gold={false} />}{" "}
              {busy === "stream" ? "Starting" : "Stream here"}
            </button>
          )}
          {streamingHere && (
            <button className="button small" type="button" disabled={busy !== null} onClick={handleStopStream}>
              Stop stream
            </button>
          )}
          {connected && !device.isActive && (
            <button
              className="button small"
              type="button"
              disabled={busy !== null}
              onClick={() =>
                run("active", "set_active_device", {}, `${device.name} is now the active device.`, "Unable to make this the active device.")
              }
            >
              Make active
            </button>
          )}
          {connected || trying ? (
            <button
              className="button small"
              type="button"
              disabled={busy === "connect"}
              onClick={() =>
                run("connect", "disconnect_device", {}, `Disconnected ${device.name}.`, "Unable to disconnect the device.")
              }
            >
              {trying ? "Stop trying" : "Disconnect"}
            </button>
          ) : (
            <button
              className="button small primary"
              type="button"
              disabled={busy === "connect" || !canDial}
              onClick={() =>
                run("connect", "connect_device", {}, `Connected to ${device.name}.`, `Unable to connect to ${device.name}.`)
              }
            >
              {busy === "connect" && <Hourglass size={16} gold={false} />}{" "}
              {busy === "connect" ? "Connecting" : "Connect"}
            </button>
          )}
          <button
            className="button small quiet danger"
            type="button"
            disabled={busy !== null}
            onClick={() => run("forget", "forget_device", {}, `Forgot ${device.name}.`, "Unable to forget the device.")}
          >
            Forget
          </button>
        </div>
      </div>

      <dl className="device-facts">
        <Metric
          label="Connection"
          hint={
            device.usbForward
              ? `127.0.0.1:${device.usbForward.localPort} forwarded to ${device.usbForward.serial} port ${device.usbForward.devicePort}`
              : !canDial
                ? "Add the address under Settings to connect"
                : undefined
          }
        >
          {endpointOf(device)}
        </Metric>
        <Metric
          label="Device"
          hint={
            device.reportsIdentity
              ? `${device.appVersion ? `App ${device.appVersion}` : "App version not reported"}${
                  device.reportedName && device.reportedName !== device.name ? `, calls itself ${device.reportedName}` : ""
                }`
              : connected
                ? "Older app: reports no details"
                : "Known once it connects"
          }
        >
          {device.model ?? "—"}
        </Metric>
        <Metric label="Screen" hint={device.refreshHz ? `${device.refreshHz} Hz` : device.screen ? "Refresh rate not reported" : undefined}>
          {device.screen ? `${device.screen.width} × ${device.screen.height}` : "—"}
        </Metric>
        <Metric label="Doing now">
          {connected ? (
            <span className="tags">
              <span className={`tag${device.active.display ? " on" : ""}`}>Display</span>
              <span className={`tag${device.active.keyboard ? " on" : ""}`}>Keyboard</span>
              <span className={`tag${device.active.touch ? " on" : ""}`}>Touch</span>
              <span className={`tag${device.active.pen ? " on" : ""}`}>Pen</span>
            </span>
          ) : (
            "—"
          )}
        </Metric>
        {device.video && (
          <Metric
            label="Stream"
            hint={
              device.video.streaming
                ? `${device.video.stats.fps.toFixed(1)} fps, ${device.video.stats.bitrateKbps} kbps`
                : `Configured, not streaming. Cap ${status.settings.refreshCapHz} fps`
            }
          >
            {device.video.width} × {device.video.height}
            {device.video.codec ? `, ${device.video.codec}` : ""}
          </Metric>
        )}
        {device.stats && (
          <Metric
            label="Link"
            hint={`${device.stats.keyEvents} key, ${device.stats.touchPackets} touch, ${device.stats.penPackets} pen packets`}
          >
            {device.stats.framesAcked} frames acked
            {device.stats.reconnects > 0 ? `, ${device.stats.reconnects} reconnects` : ""}
          </Metric>
        )}
        <Metric label="Last seen">{connected ? "Now" : device.lastSeen ?? "Never connected"}</Metric>
      </dl>

      <details className="disclosure">
        <summary>Settings for {device.name}</summary>
        <div className="disclosure-body">
          <DeviceSpecifics device={device} stateLabel={state.label} />

          <section className="settings-section">
            <h4 className="subhead">Connection</h4>
            <div className="form-grid">
            <Field
              label="Preferred route"
              hint={
                device.routes?.usb && device.routes?.wifi
                  ? "Known by cable and by address. Automatic uses USB while the cable is attached and Wi-Fi when it is not."
                  : device.routes?.usb
                    ? "Known by cable only. Save an address below to add a Wi-Fi route."
                    : "Known by address only. Plug the device in and connect once to add a USB route."
              }
            >
              <Select
                value={(device.preferredRoute ?? "auto") as string}
                disabled={busy === "route"}
                onChange={(next) =>
                  run(
                    "route",
                    "set_device_usb_options",
                    { preferredRoute: next },
                    connected ? "Preferred route saved. It applies the next time this device connects." : "Preferred route saved.",
                    "Unable to set the preferred route."
                  )
                }
                options={[
                  { value: "auto", label: "Automatic (USB when attached, else Wi-Fi)" },
                  { value: "usb", label: "USB only" },
                  { value: "wifi", label: "Wi-Fi only" },
                ]}
              />
            </Field>

            <Field
              label="USB mode"
              hint={
                device.usbModeAvailable === false
                  ? `${USB_MODE_SHORT[device.usbModeResolved ?? "accessory"]} is not available now. ${device.usbModeNote ?? ""}`
                  : device.usbMode === "auto" || !device.usbMode
                    ? `${usbModeText("auto", device.usbModeResolved)}. The best mode that is available is chosen when the device connects.`
                    : device.usbModeNote ?? usbModes.find((mode) => mode.mode === device.usbMode)?.note
              }
            >
              <Select
                value={(device.usbModeSetting ?? "") as string}
                disabled={busy === "usbmode"}
                onChange={(next) =>
                  run("usbmode", "set_device_usb_options", { usbMode: next || "default" }, "USB mode saved.", "Unable to set the USB mode.")
                }
                options={[
                  {
                    value: "",
                    label: `Host default (${hostDefaultMode === "auto" ? usbModeText("auto", device.usbModeResolved) : USB_MODE_SHORT[hostDefaultMode]})`,
                  },
                  { value: "auto", label: device.usbModeSetting === "auto" ? usbModeText("auto", device.usbModeResolved) : "Automatic" },
                  ...usbModeOptions(usbModes),
                ]}
              />
            </Field>

            <FieldGroup label="Connecting" hint="Connects when the host starts or the device is plugged in, and reconnects when the link drops.">
              <Check
                label="Connect automatically"
                checked={device.autoConnect}
                disabled={busy === "auto"}
                onChange={(checked) =>
                  run(
                    "auto",
                    "set_device_auto_connect",
                    { autoConnect: checked },
                    checked ? "This device now connects automatically." : "Automatic connection is off.",
                    "Unable to change automatic connection."
                  )
                }
              />
            </FieldGroup>

            </div>
          <form className="stack" onSubmit={handleEndpointSave}>
            <h5 className="subhead">Address and port</h5>
            <div className="form-grid">
              <ConnectionFields
                part="endpoint"
                usbPort
                value={endpoint}
                usbDevices={usb.usbDevices}
                onChange={(next) => {
                  setEndpoint(next);
                  setEndpointDirty(true);
                }}
                onTransportChange={(transport) => {
                  if (transport === "usb") {
                    usb.refreshUsbDevices();
                  }
                }}
              />
            </div>
            {usb.usbError && <p className="note error">{usb.usbError}</p>}
            <div className="actions">
              <button className="button small" type="submit" disabled={!endpointDirty || busy === "endpoint"}>
                Save connection
              </button>
              {endpoint.transport === "usb" && (
                <button className="button small quiet" type="button" disabled={usb.usbLoading} onClick={usb.refreshUsbDevices}>
                  Refresh USB devices
                </button>
              )}
            </div>
          </form>
          </section>

          <section className="settings-section">
            <h4 className="subhead">Display and virtual display</h4>
            <DisplaySection
              device={device}
              displays={displays}
              busy={busy === "display"}
              save={(displayId, mode, done) =>
                run("display", "set_device_display", { displayId, mode }, done, "Unable to save the display for this device.")
              }
            />
            {device.displayCaps ? (
              <DisplayCapsDetails caps={device.displayCaps} />
            ) : (
              <p className="note">
                This device has not reported its display modes and decoder limits. App versions that support it send
                them when the device connects.
              </p>
            )}
          </section>

          <section className="settings-section">
            <h4 className="subhead">Stream</h4>
          <StreamSettings
            device={device}
            defaults={status.settings}
            busy={busy === "stream-settings"}
            save={(next, done) =>
              run("stream-settings", "set_device_stream_overrides", { overrides: next }, done, "Unable to save the stream settings.")
            }
          />
            <FrameRateSetting
              device={device}
              defaultHz={status.settings.refreshCapHz}
              busy={busy === "stream-settings"}
              save={(next, done) =>
                run("stream-settings", "set_device_stream_overrides", { overrides: next }, done, "Unable to save the stream settings.")
              }
            />
            <StreamSizeSettings
              device={device}
              busy={busy === "stream-settings"}
              save={(next, done) =>
                run("stream-settings", "set_device_stream_overrides", { overrides: next }, done, "Unable to save the stream settings.")
              }
            />
          </section>

          <section className="settings-section">
            <h4 className="subhead">Remote input (keyboard, touch, mouse)</h4>
            <InputSettingsEditor
              part="input"
              values={inputSettings}
              defaults={inputDefaults}
              overrides={device.inputOverrides ?? {}}
              busy={busy === "permissions"}
              onChange={saveInput}
            />
            <p className="note">
              Injected from this device now: {effective.length > 0 ? effective.join(", ") : "nothing"}. The defaults for
              all devices are on the <Link href="/input">Input</Link> view.
            </p>
          </section>

          <section className="settings-section">
            <h4 className="subhead">Pen</h4>
            <InputSettingsEditor
              part="pen"
              values={inputSettings}
              defaults={inputDefaults}
              overrides={device.inputOverrides ?? {}}
              busy={busy === "permissions"}
              onChange={saveInput}
            />
            {connected && (
              <p className="note">The pen of this device is {device.penInRange ? "in range" : "not in range"}.</p>
            )}
          </section>

          <section className="settings-section">
            <h4 className="subhead">Sync</h4>
            <div className="form-grid">
            <FieldGroup
              label="Settings sync"
              hint={
                !device.reportsIdentity
                  ? "Whether this device can sync is known once it connects with an up-to-date app."
                  : !syncSupported
                    ? "Update the device app to sync profiles from here."
                    : `${PROFILE_STATUS[device.profile.status] ?? device.profile.status}${
                        device.profile.error ? `: ${device.profile.error}` : ""
                      }.`
              }
            >
              <Check
                label="Sync settings with this device"
                checked={device.syncEnabled}
                disabled={!syncSupported || busy === "sync"}
                onChange={(checked) =>
                  run(
                    "sync",
                    "set_device_sync_enabled",
                    { enabled: checked },
                    checked ? "Profile sync is on for this device." : "Profile sync is off for this device.",
                    "Unable to change profile sync."
                  )
                }
              />
              <button
                className="button small"
                type="button"
                disabled={!syncSupported || !connected || !device.syncEnabled || busy === "sync"}
                title={
                  !syncSupported
                    ? "This device's app does not support profile sync."
                    : !connected
                      ? "Connect the device to sync."
                      : !device.syncEnabled
                        ? "Turn sync on first."
                        : undefined
                }
                onClick={() => run("sync", "sync_profile_now", {}, "Profile sync started.", "Unable to sync the profile.")}
              >
                Sync now
              </button>
            </FieldGroup>
            </div>
            <SyncModeSetting
              device={device}
              busy={busy === "sync"}
              onChange={(mode) =>
                run(
                  "sync",
                  "set_device_sync_mode",
                  { mode },
                  mode === "shared" ? "This device shares its settings with the other devices." : "This device's settings are kept separate.",
                  "Unable to change how this device's settings are synced."
                )
              }
            />
          </section>
        </div>
      </details>
    </li>
  );
}

// ---- The view ---------------------------------------------------------------------------

type NewDeviceForm = {
  name: string;
  params: ConnectParams;
  autoConnect: boolean;
  inputPermissions: InputPermissions;
};

const initialForm: NewDeviceForm = {
  name: "",
  params: defaultConnectParams,
  autoConnect: false,
  inputPermissions: { enableInput: true, touch: true, pen: true, keyboard: true },
};

export default function DevicesPage() {
  const host = useHost();
  const { backend, status, devices, setDevices, connectedDevices, activeDevice, lifecycle, inputStatus } = host;
  const { availableDevices, available } = host;
  const usbStatus = available?.usb ?? null;
  const savedRows = useLingering(devices, (device) => device.id);
  const networkStatus = useNetworkStatus();
  const networkOffered = offeredNetworkDevices(networkStatus);
  // A device that is on USB and on the network is one entry: its network row carries both routes.
  const mergedSerials = new Set(networkOffered.map((device) => device.usbSerial).filter(Boolean));
  const availableRows = useLingering(
    availableDevices.filter((device) => !device.usb || !mergedSerials.has(device.usb.serial)),
    (device) => device.id
  );
  const networkRows = useLingering(networkOffered, (device) => device.id);
  const [pairedIds, setPairedIds] = useState<string[]>([]);
  useEffect(() => {
    invoke<string[]>("paired_device_ids")
      .then((ids) => setPairedIds(ids ?? []))
      .catch(() => undefined);
  }, [devices.map((device) => device.deviceUid ?? "").join(",")]); // eslint-disable-line react-hooks/exhaustive-deps
  const toast = useToast();
  const usb = useUsbDevices();
  const dialog = useRef<HTMLDialogElement>(null);
  const [adding, setAdding] = useState(false);
  const [form, setForm] = useState<NewDeviceForm>(initialForm);
  const [busy, setBusy] = useState(false);
  const [displays, setDisplays] = useState<DisplayInfo[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [profile, setProfile] = useState<ProfileSummary | null>(null);

  // The stored profile changes when a device syncs; the sync states arrive with the list.
  const syncSignature = devices.map((device) => `${device.id}:${device.profile.status}:${device.profile.hostTimestampMs}`).join("|");
  useEffect(() => {
    let cancelled = false;
    invoke<ProfileSummary | null>("profile_status")
      .then((summary) => !cancelled && setProfile(summary ?? null))
      .catch(() => !cancelled && setProfile(null));
    return () => {
      cancelled = true;
    };
  }, [syncSignature]);

  const loadDisplays = useCallback(async () => {
    try {
      setDisplays((await invoke<DisplayInfo[]>("list_displays")) ?? []);
    } catch (_error) {
      setDisplays([]);
    }
  }, []);

  const { refreshDevices } = host;
  useEffect(() => {
    let cancelled = false;
    loadDisplays();
    refreshDevices().finally(() => {
      if (!cancelled) {
        setLoaded(true);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [loadDisplays, refreshDevices]);

  useEffect(() => {
    const element = dialog.current;
    if (!element) {
      return;
    }
    if (adding && !element.open) {
      element.showModal();
    } else if (!adding && element.open) {
      element.close();
    }
  }, [adding]);

  const handleRefresh = async () => {
    const list = await host.refreshDevices();
    loadDisplays();
    if (list) {
      toast("Device list refreshed.", "success");
    } else {
      toast("Unable to refresh devices.", "error");
    }
  };

  const handleConnectAll = async () => {
    try {
      const list = await invoke<DeviceView[]>("connect_all_devices");
      setDevices(list ?? []);
      toast("Connecting every saved device.", "info");
    } catch (err) {
      toast(describeError(err, "Unable to connect the devices."), "error");
      console.error(err);
    }
  };

  const closeDialog = () => {
    setAdding(false);
    setForm(initialForm);
  };

  const handleAdd = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const andConnect = (event.nativeEvent as SubmitEvent).submitter?.getAttribute("data-intent") === "connect";
    const overUsb = form.params.transport === "usb";
    const known = new Set(devices.map((device) => device.id));
    setBusy(true);
    try {
      const list = await invoke<DeviceView[]>("add_device", {
        device: {
          name: form.name.trim() || null,
          transport: overUsb ? "usb" : "tcp",
          address: overUsb ? null : form.params.host.trim() || null,
          port: form.params.port,
          adbSerial: overUsb ? form.params.usbSerial || null : null,
          autoConnect: form.autoConnect,
          inputPermissions: form.inputPermissions,
        },
      });
      setDevices(list ?? []);
      // The host updates a device it already knows by address or serial instead of adding
      // it twice, so the saved device is the new id, or else the one with this endpoint.
      const saved =
        (list ?? []).find((device) => !known.has(device.id)) ??
        (list ?? []).find((device) =>
          overUsb
            ? device.transport === "usb" && (device.adbSerial ?? "") === form.params.usbSerial
            : device.address === form.params.host.trim() && device.port === form.params.port
        );
      toast(saved ? `Saved ${saved.name}.` : "Device saved.", "success");
      closeDialog();
      if (andConnect && saved) {
        try {
          const connected = await invoke<DeviceView[]>("connect_device", { deviceId: saved.id });
          setDevices(connected ?? []);
          toast(`Connected to ${saved.name}.`, "success");
        } catch (err) {
          toast(describeError(err, `Unable to connect to ${saved.name}.`), "error");
          host.refreshDevices();
        }
      }
    } catch (err) {
      toast(describeError(err, "Unable to save the device."), "error");
      console.error(err);
    } finally {
      setBusy(false);
    }
  };

  const streamingTo = activeDevice?.state === "connected" && activeDevice.active.display ? activeDevice : null;
  const others = connectedDevices.filter((device) => device.id !== streamingTo?.id);
  const canAdd = form.params.transport === "usb" || Boolean(form.params.host.trim());
  const offlineCount = devices.filter((device) => device.state === "offline" || device.state === "error").length;
  const hostInputOff = inputStatus ? !inputStatus.settings.enableInput : false;

  return (
    <>
      <PageHeader
        eyebrow="Devices"
        title="Devices"
        lede="Every device this host knows, how it is reached, and what it is doing right now."
      >
        <button className="button quiet" type="button" onClick={handleRefresh}>
          Refresh
        </button>
        <button className="button" type="button" disabled={offlineCount === 0} onClick={handleConnectAll}>
          Connect all
        </button>
        <button className="button" type="button" onClick={openPairDialog}>
          Pair a device
        </button>
        <button className="button primary" type="button" onClick={() => setAdding(true)}>
          Add device
        </button>
      </PageHeader>

      {devices.length > 0 && (
        <div className="banner" role="status">
          <p>
            <strong>
              {streamingTo
                ? `Streaming to ${streamingTo.name}.`
                : connectedDevices.length > 0
                  ? "Connected, not streaming."
                  : "No device connected."}
            </strong>{" "}
            The display streams to one device at a time.
            {streamingTo && others.length > 0
              ? ` ${others.map((device) => device.name).join(", ")} ${others.length === 1 ? "keeps" : "keep"} working as keyboard, macro pad, touch and pen input.`
              : " Other connected devices keep working as keyboard, macro pad, touch and pen input."}
            {hostInputOff && (
              <>
                {" "}
                Input from every device is switched off on the <Link href="/input">Input</Link> view.
              </>
            )}
          </p>
        </div>
      )}

      <Card
        title="Available devices"
        subtitle={
          backend !== "online"
            ? undefined
            : availableRows.length + networkRows.length > 0
              ? `${availableRows.length + networkRows.length} detected and not added yet`
              : "Detected devices that are not added yet appear here by themselves"
        }
        actions={
          <button
            className="button small quiet"
            type="button"
            onClick={async () => {
              try {
                await invoke("refresh_usb_devices");
              } catch (_error) {
                // The plain refresh below still runs.
              }
              host.refreshAvailable();
              host.refreshDevices();
            }}
          >
            Look again
          </button>
        }
      >
        {usbStatus && (usbStatus.adb.state === "missing" || usbStatus.adb.state === "error") && (
          <p className="note error" role="status">
            {usbStatus.adb.state === "missing" ? "USB detection is off: " : "USB detection is failing: "}
            {usbStatus.adb.message}
          </p>
        )}

        {availableRows.length + networkRows.length > 0 ? (
          <ul className="device-list">
            {availableRows.map(({ item, leaving }) =>
              item.usb ? <AvailableCard key={item.id} device={item} usbStatus={usbStatus} leaving={leaving} /> : null
            )}
            {networkRows.map(({ item, leaving }) => (
              <NetworkDeviceCard key={item.id} device={item} leaving={leaving} />
            ))}
          </ul>
        ) : (
          <EmptyState
            title={usbStatus?.adb.state === "starting" ? "Looking for devices on USB" : "Nothing new detected"}
            actions={
              <>
                <button className="button" type="button" onClick={openPairDialog}>
                  Pair a device
                </button>
                <button className="button" type="button" onClick={() => setAdding(true)}>
                  Add by address
                </button>
              </>
            }
          >
            Plug a device in with a USB cable, unlock it and allow USB debugging when it asks: it shows up here within a
            few seconds, with Add and Add and connect. To find devices on the network, turn discovery on at both ends:
            &quot;Find devices on the network automatically&quot; in Settings here and &quot;Announce this device on the
            network&quot; on the device. Or pair a device by QR code. Devices already added are listed under Saved
            devices, not here.
          </EmptyState>
        )}

        <p className="note">
          {usbStatus
            ? usbStatus.adb.state === "ok"
              ? `USB: watching for devices (${usbStatus.watching === "polling+notifications" ? "plug-in notifications and a check every 2 seconds" : "a check every 2 seconds"}). `
              : ""
            : "USB detection needs the host backend. "}
          {available?.network.message ?? "Network discovery needs the host backend."}
        </p>
      </Card>

      <Card
        title="Saved devices"
        subtitle={
          backend === "online" ? `${devices.length} saved, ${connectedDevices.length} connected` : undefined
        }
        busy={!loaded}
      >
        {!loaded && <Loading>Reading the device list</Loading>}

        {loaded && devices.length === 0 && (
          <EmptyState
            title="No devices yet"
            actions={
              <>
                <button className="button primary" type="button" onClick={() => setAdding(true)}>
                  Add device
                </button>
                <Link className="button quiet" href="/session">
                  Connect once from Session
                </Link>
              </>
            }
          >
            Open UberDisplay on the device, then plug it in and add it from Available devices above, or add it here
            with the address it shows. Saved devices keep their own name, input permissions and display.
          </EmptyState>
        )}

        {savedRows.length > 0 && (
          <ul className="device-list">
            {savedRows.map(({ item, leaving }) => (
              <DeviceCard
                key={item.id}
                device={item}
                displays={displays}
                streamingTo={streamingTo}
                leaving={leaving}
                paired={!!item.deviceUid && pairedIds.includes(item.deviceUid.toLowerCase())}
              />
            ))}
          </ul>
        )}
      </Card>

      <Card title="Host" subtitle="What this PC has ready for a device">
        <div className="status-row">
          <Status tone={status.driver.installed ? (status.driver.active ? "ok" : "warn") : "idle"}>
            {status.driver.installed
              ? status.driver.active
                ? "Display driver active"
                : "Display driver installed, idle"
              : "Display driver missing"}
          </Status>
          <Status
            tone={
              !usbStatus || usbStatus.adb.state === "off"
                ? "idle"
                : usbStatus.adb.state === "ok"
                  ? "ok"
                  : usbStatus.adb.state === "starting"
                    ? "busy"
                    : "warn"
            }
          >
            {!usbStatus || usbStatus.adb.state === "off"
              ? "USB detection off"
              : usbStatus.adb.state === "ok"
                ? `USB detection on, ${usbStatus.devices.length} attached`
                : usbStatus.adb.state === "starting"
                  ? "USB detection starting"
                  : usbStatus.adb.state === "missing"
                    ? "adb not installed"
                    : "USB detection failing"}
          </Status>
          <Status tone={lifecycle === "error" ? "danger" : lifecycle === "streaming" ? "ok" : "idle"}>
            Session {lifecycle}
          </Status>
          <Status tone={hostInputOff ? "idle" : "ok"}>{hostInputOff ? "Host-wide input off" : "Host-wide input on"}</Status>
        </div>
        <p className="note">
          {profile
            ? `Synced profile on this PC: revision ${profile.revision}, ${profile.sizeBytes} bytes, saved ${new Date(
                profile.storedAtMs
              ).toLocaleString()}${
                profile.sourceDeviceId
                  ? `, from ${devices.find((device) => device.id === profile.sourceDeviceId)?.name ?? "a device no longer saved"}`
                  : ""
              }.`
            : "No synced profile is stored on this PC yet. It arrives from a device with profile sync on."}
        </p>
        <p className="note">
          Frame rate, codec and quality are under <Link href="/display">Display &amp; codec</Link>. A custom stream size
          is under <Link href="/session">Session</Link>. Host-wide input switches are under{" "}
          <Link href="/input">Input</Link>.
        </p>
      </Card>

      <dialog className="sheet" ref={dialog} aria-labelledby="device-sheet-title" onClose={() => adding && closeDialog()}>
        <form onSubmit={handleAdd}>
          <div className="sheet-head">
            <h2 id="device-sheet-title">Add a device</h2>
            <p>The device shows its address in the UberDisplay app. A device the host already knows is updated.</p>
          </div>
          <div className="sheet-body">
            <div className="form-grid">
              <Field label="Name" hint="Optional. Left empty, the host names it after its address or model." wide>
                <input
                  className="input"
                  value={form.name}
                  onChange={(event) => setForm({ ...form, name: event.target.value })}
                  placeholder="Galaxy Tab S8"
                  autoFocus
                />
              </Field>
              <ConnectionFields
                part="endpoint"
                usbPort
                value={form.params}
                usbDevices={usb.usbDevices}
                onChange={(params) => setForm({ ...form, params })}
                onTransportChange={(transport) => {
                  usb.clearUsbError();
                  if (transport === "usb") {
                    usb.refreshUsbDevices();
                  }
                }}
              />
              <FieldGroup
                label="Input this device may send"
                hint="These can only narrow the host-wide switches on the Input view."
                wide
              >
                {(
                  [
                    ["enableInput", "Enable input"],
                    ["keyboard", "Keyboard"],
                    ["touch", "Touch"],
                    ["pen", "Pen"],
                  ] as const
                ).map(([key, label]) => (
                  <Check
                    key={key}
                    label={label}
                    checked={form.inputPermissions[key]}
                    onChange={(checked) =>
                      setForm({ ...form, inputPermissions: { ...form.inputPermissions, [key]: checked } })
                    }
                  />
                ))}
              </FieldGroup>
              <FieldGroup label="Connecting" wide>
                <Check
                  label="Connect automatically when the host starts"
                  checked={form.autoConnect}
                  onChange={(checked) => setForm({ ...form, autoConnect: checked })}
                />
              </FieldGroup>
            </div>
            {usb.usbError && <p className="note error">{usb.usbError}</p>}
          </div>
          <div className="sheet-foot">
            {form.params.transport === "usb" && (
              <button className="button quiet" type="button" disabled={usb.usbLoading} onClick={usb.refreshUsbDevices}>
                Refresh USB devices
              </button>
            )}
            <button className="button quiet" type="button" onClick={closeDialog}>
              Cancel
            </button>
            <button className="button" type="submit" disabled={busy}>
              Save device
            </button>
            <button
              className="button primary"
              type="submit"
              data-intent="connect"
              disabled={busy || !canAdd}
              title={!canAdd ? "Enter the device address first." : undefined}
            >
              Save and connect
            </button>
          </div>
        </form>
      </dialog>
    </>
  );
}
