"use client";

// Available devices that adb does not list: a device on the cable with USB debugging off, or
// one that answered over USB tethering. The host lists them with the USB modes that can reach
// them (`list_usb_devices` → `cableOnly`, pc/src-tauri/src/usb_cable.rs `CableOnlyView`).
// Adding one saves it by its USB serial, as for a device adb lists; it then connects with the
// host's USB mode (Automatic by default).

import { useState } from "react";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import { linkSpeedText, type CableOnlyDevice, type DeviceView } from "../lib/types";
import { useToast } from "./Toast";
import { Hourglass } from "./ui";

export function CableOnlyCard({ device }: { device: CableOnlyDevice }) {
  const host = useHost();
  const toast = useToast();
  const [busy, setBusy] = useState<"add" | "connect" | null>(null);
  const noSerial = !device.serial;

  const add = async (andConnect: boolean) => {
    if (!device.serial) {
      return;
    }
    setBusy(andConnect ? "connect" : "add");
    const what = andConnect ? `Unable to connect to ${device.name}.` : `Unable to add ${device.name}.`;
    try {
      const list = await invoke<DeviceView[]>(andConnect ? "connect_usb_device" : "add_usb_device", {
        serial: device.serial,
        options: { devicePort: device.tetherPort ?? null, usbMode: null, autoConnect: true, name: null },
      });
      host.setDevices(list ?? []);
      toast(andConnect ? `Added and connected ${device.name}.` : `Added ${device.name}.`, "success");
    } catch (err) {
      toast(describeError(err, what), "error", { error: err, what });
      host.refreshDevices();
    } finally {
      setBusy(null);
      host.refreshAvailable();
    }
  };

  const reason = noSerial
    ? "Windows did not report this device's USB serial, so it cannot be saved as a USB device. Switch on USB debugging once, or add it by the address shown."
    : !device.reachable
      ? device.status
      : undefined;

  return (
    <li className="device available">
      <div className="device-head">
        <div className="device-name">
          <h3>{device.name}</h3>
          <span className="tag">USB</span>
          {device.tetherAddress && <span className="tag on">USB tethering</span>}
          {device.serial && <span className="device-serial">{device.serial}</span>}
          <span className="status">
            <span className={`dot ${device.reachable ? "ok" : "warn"}`} aria-hidden="true" />
            <span>{device.reachable ? "Ready" : "Not reachable yet"}</span>
          </span>
          <p className="note device-reason">
            {device.status}
            {device.tetherAddress
              ? ` Answered at ${device.tetherAddress}, port ${device.tetherPort ?? 1445}${device.linkSpeedBps ? `, link ${linkSpeedText(device.linkSpeedBps)}` : ""}.`
              : ""}
          </p>
        </div>
        <div className="actions">
          <button className="button small" type="button" disabled={busy !== null || noSerial} title={noSerial ? reason : undefined} onClick={() => add(false)}>
            {busy === "add" && <Hourglass size={16} gold={false} />} {busy === "add" ? "Adding" : "Add"}
          </button>
          <button
            className="button small primary"
            type="button"
            disabled={busy !== null || noSerial || !device.reachable}
            title={reason}
            onClick={() => add(true)}
          >
            {busy === "connect" && <Hourglass size={16} gold={false} />} {busy === "connect" ? "Connecting" : "Add and connect"}
          </button>
        </div>
      </div>
      <details className="disclosure">
        <summary>USB modes for this device</summary>
        <div className="disclosure-body">
          <ul className="plain-list">
            {device.modes.map((mode) => (
              <li key={mode.mode}>
                <strong>{mode.label}:</strong> {mode.available ? "can connect. " : "not now. "}
                {mode.note}
              </li>
            ))}
          </ul>
        </div>
      </details>
    </li>
  );
}
