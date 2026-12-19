"use client";

// What the Devices list and a device's own settings page both say about a device: its
// state, why it is waiting, how it is reached, and the actions that act on it.

import { useState } from "react";
import { useToast } from "./Toast";
import { Hourglass, type SelectOption, type Tone } from "./ui";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import {
  defaultConnectParams,
  USB_MODE_LABELS,
  usbModeText,
  type ConnectParams,
  type DeviceView,
  type InputOverrides,
  type InputPermissions,
  type StreamOverrides,
  type UsbModeInfo,
  type UsbPresence,
} from "../lib/types";

export const STATE: Record<DeviceView["state"], { tone: Tone; label: string }> = {
  connected: { tone: "ok", label: "Connected" },
  connecting: { tone: "busy", label: "Connecting" },
  waiting: { tone: "warn", label: "Waiting for device" },
  offline: { tone: "idle", label: "Offline" },
  error: { tone: "danger", label: "Error" },
};

/** Why a device is waiting or in error, in plain words. */
export const reasonOf = (device: DeviceView): string | null => {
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

export const USB_MODE_SHORT = USB_MODE_LABELS;

/** The route in use or the one a connect would take; older hosts only say `transport`. */
export const routeOf = (device: DeviceView): "usb" | "wifi" | null =>
  device.route !== undefined ? device.route ?? null : device.transport === "usb" ? "usb" : device.address ? "wifi" : null;

export const endpointOf = (device: DeviceView): string => {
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
  debuggingOff: { tone: "warn", label: "USB debugging is off" },
};

export const usbStateOf = (usb: UsbPresence) => USB_STATE[usb.status] ?? { tone: "idle" as Tone, label: usb.status };

/** adb can reach the device, so a connect can at least be tried. */
export const usbDialable = (usb: UsbPresence) => usb.adbState === "device";

/** Opens the app on the device over adb. Shown only when the app is installed and not running. */
export function OpenAppButton({ usb }: { usb: UsbPresence }) {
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
          toast(describeError(err, "Unable to open the app on the device."), "error", { error: err, what: "Unable to open the app on the device." });
        } finally {
          setBusy(false);
        }
      }}
    >
      {busy && <Hourglass size={16} gold={false} />} {busy ? "Opening" : "Open the app on the device"}
    </button>
  );
}

/** The USB modes as choices. A mode that cannot be used right now stays a choice: it may become usable later. */
export function usbModeOptions(modes: UsbModeInfo[]): SelectOption[] {
  return modes.map((mode) => ({
    value: mode.mode,
    label: `${mode.label}${mode.available ? "" : " (not available now)"}`,
    description: mode.note || undefined,
  }));
}

export const inputNames = (permissions: InputPermissions): string[] =>
  permissions.enableInput
    ? ([permissions.keyboard ? "keyboard" : null, permissions.touch ? "touch" : null, permissions.pen ? "pen" : null].filter(Boolean) as string[])
    : [];

export const PROFILE_STATUS: Record<string, string> = {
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

export const toParams = (device: DeviceView): ConnectParams => ({
  ...defaultConnectParams,
  transport: device.transport === "usb" ? "usb" : "wifi",
  host: device.address ?? "",
  port: device.port || 1445,
  usbSerial: device.adbSerial ?? "",
});

const set = (value: unknown) => value !== null && value !== undefined;

/** How many settings a device has a value of its own for, across every section. */
export function overrideCount(device: DeviceView): number {
  const stream = Object.values((device.streamOverrides ?? {}) as StreamOverrides).filter(set).length;
  const input = Object.values((device.inputOverrides ?? {}) as InputOverrides).filter(set).length;
  return (
    stream +
    input +
    (device.targetDisplayId ? 1 : 0) +
    (device.displayMode ? 1 : 0) +
    (device.usbModeSetting ? 1 : 0) +
    (device.preferredRoute && device.preferredRoute !== "auto" ? 1 : 0) +
    (device.syncMode === "separate" ? 1 : 0)
  );
}

/** The link to a device's own settings page, optionally at one section. */
export const deviceHref = (id: string, section?: string) => `/device?id=${encodeURIComponent(id)}${section ? `#${section}` : ""}`;

/** A failed device action, kept so the view can show it in place until it is retried or closed. */
export type DeviceFailure = { what: string; error: unknown; retry: () => void };

/**
 * The actions on one device that both views offer. Each runs once at a time; a failure is kept
 * in `failed` (shown in place by the view, with its details) and the list is read again, so
 * nothing stays half-shown.
 */
export function useDeviceActions(device: DeviceView) {
  const host = useHost();
  const toast = useToast();
  const [busy, setBusy] = useState<string | null>(null);
  const [failed, setFailed] = useState<DeviceFailure | null>(null);

  /** Runs a device command that resolves to the fresh list. Returns whether it worked. */
  const run = async (action: string, command: string, args: Record<string, unknown>, done: string | null, failedText: string): Promise<boolean> => {
    if (busy !== null) {
      return false;
    }
    setBusy(action);
    setFailed(null);
    try {
      const list = await invoke<DeviceView[]>(command, { deviceId: device.id, ...args });
      host.setDevices(list ?? []);
      if (done) {
        toast(done, "success");
      }
      return true;
    } catch (err) {
      setFailed({ what: failedText.replace(/^Unable to /, "").replace(/\.$/, ""), error: err, retry: () => void run(action, command, args, done, failedText) });
      host.refreshDevices();
      return false;
    } finally {
      setBusy(null);
    }
  };

  /** Makes this the active device, sends it a video session, and starts the stream. */
  const streamHere = async () => {
    if (busy !== null) {
      return;
    }
    setBusy("stream");
    setFailed(null);
    try {
      const started = await invoke<{ codecName: string; width: number; height: number }>("stream_to_device", { deviceId: device.id });
      host.refreshDevices();
      toast(`Streaming to ${device.name} at ${started.width} × ${started.height}, ${started.codecName}.`, "success");
    } catch (err) {
      setFailed({ what: `start the stream to ${device.name}`, error: err, retry: () => void streamHere() });
      host.refreshDevices();
    } finally {
      setBusy(null);
    }
  };

  const stopStream = async () => {
    if (busy !== null) {
      return;
    }
    setBusy("stream");
    try {
      await host.stopSession();
      toast("Stream stopped. The device stays connected.", "success");
    } catch (err) {
      setFailed({ what: "stop the stream", error: err, retry: () => void stopStream() });
    } finally {
      setBusy(null);
    }
  };

  return {
    busy,
    failed,
    clearFailed: () => setFailed(null),
    run,
    streamHere,
    stopStream,
    connect: () => run("connect", "connect_device", {}, `Connected to ${device.name}.`, `Unable to connect to ${device.name}.`),
    disconnect: () => run("connect", "disconnect_device", {}, `Disconnected ${device.name}.`, "Unable to disconnect the device."),
  };
}
