"use client";

// Devices found on the network (pc/src-tauri/src/net_discovery.rs): the rows under
// "Available devices", and the settings card. Discovery is off until its setting is on.

import { useEffect, useState } from "react";
import { agoText, openPairDialog, type NetworkDevice, type NetworkSettings, type NetworkStatus } from "../lib/discovery";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import type { DeviceView } from "../lib/types";
import { useToast } from "./Toast";
import { Card, Check, FieldGroup, Hourglass, Metric, Metrics } from "./ui";

/** The network part of `available_devices`, typed. */
export function useNetworkStatus(): NetworkStatus | null {
  const { available } = useHost();
  return (available?.network as NetworkStatus | undefined) ?? null;
}

/** The devices found on the network that are not saved. */
export const offeredNetworkDevices = (status: NetworkStatus | null): NetworkDevice[] =>
  (status?.devices ?? []).filter((device) => !device.savedId);

/** One row of "Available devices" for a device found on the network. */
export function NetworkDeviceCard({ device, leaving }: { device: NetworkDevice; leaving: boolean }) {
  const host = useHost();
  const toast = useToast();
  const [busy, setBusy] = useState<"add" | "connect" | null>(null);

  const add = async (andConnect: boolean) => {
    setBusy(andConnect ? "connect" : "add");
    try {
      const list = await invoke<DeviceView[]>("add_network_device", { id: device.id, connect: andConnect }, { timeoutMs: 45_000 });
      host.setDevices(list ?? []);
      toast(andConnect ? `Added and connected ${device.name}.` : `Added ${device.name}.`, "success");
    } catch (err) {
      // The device is saved even when the first connect fails; the list shows it with the reason.
      toast(describeError(err, andConnect ? `Unable to connect to ${device.name}.` : `Unable to add ${device.name}.`), "error", { error: err, what: andConnect ? `Unable to connect to ${device.name}.` : `Unable to add ${device.name}.` });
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
          <span className="tag">Network</span>
          {device.usbSerial && <span className="tag">USB</span>}
          <span className="device-serial">
            {device.address}:{device.port}
          </span>
          <p className="note device-reason">
            {[device.model, device.appVersion ? `app ${device.appVersion}` : null].filter(Boolean).join(", ") || "Announced on the network"}
            {device.usbSerial ? `. Also attached over USB (${device.usbSerial}): saved as one device with both routes.` : "."}
          </p>
        </div>
        <div className="actions">
          <button className="button small" type="button" disabled={busy !== null || leaving} onClick={() => add(false)}>
            {busy === "add" && <Hourglass size={16} gold={false} />} {busy === "add" ? "Adding" : "Add"}
          </button>
          <button className="button small primary" type="button" disabled={busy !== null || leaving} onClick={() => add(true)}>
            {busy === "connect" && <Hourglass size={16} gold={false} />} {busy === "connect" ? "Connecting" : "Add and connect"}
          </button>
        </div>
      </div>
    </li>
  );
}

/** Reads and saves the network discovery settings; shared by Settings and the guide. */
export function useNetworkSettings(): {
  settings: NetworkSettings | null;
  busy: boolean;
  save: (next: NetworkSettings) => Promise<void>;
} {
  const toast = useToast();
  const { refreshAvailable } = useHost();
  const [settings, setSettings] = useState<NetworkSettings | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    invoke<NetworkSettings>("get_network_settings")
      .then((value) => !cancelled && setSettings(value))
      .catch(() => !cancelled && setSettings(null));
    return () => {
      cancelled = true;
    };
  }, []);

  const save = async (next: NetworkSettings) => {
    const before = settings;
    setSettings(next);
    setBusy(true);
    try {
      setSettings(await invoke<NetworkSettings>("set_network_settings", { settings: next }));
      refreshAvailable();
    } catch (err) {
      setSettings(before);
      toast(describeError(err, "Unable to save the network discovery settings."), "error", { error: err, what: "Unable to save the network discovery settings." });
    } finally {
      setBusy(false);
    }
  };

  return { settings, busy, save };
}

/** Settings: "Network discovery", next to the USB card. */
export function NetworkDiscoveryCard() {
  const { settings, busy, save } = useNetworkSettings();
  const status = useNetworkStatus();
  const found = status?.devices?.length ?? 0;

  return (
    <Card
      className="span-12 wide-4"
      title="Network discovery"
      subtitle={settings ? "Saved on this PC. Off until it is switched on here." : "Needs the host backend."}
    >
      {settings && (
        <div className="form-grid">
          <FieldGroup
            label="Devices on the network"
            wide
            hint="While this is on, the host sends and listens for local-network announcements (mDNS) to find devices that have Announce this device on the network switched on. While it is off, nothing is sent or listened for."
          >
            <Check
              label="Find devices on the network automatically"
              checked={settings.enabled}
              disabled={busy}
              onChange={(checked) => save({ ...settings, enabled: checked })}
            />
            <Check
              label="Connect saved devices when they are found"
              checked={settings.autoConnectSaved}
              disabled={busy || !settings.enabled}
              title={settings.enabled ? undefined : "Needs network discovery to be on."}
              onChange={(checked) => save({ ...settings, autoConnectSaved: checked })}
            />
          </FieldGroup>
        </div>
      )}
      {status && (
        <p className={`note${status.state === "error" ? " error" : ""}`} role="status">
          {status.state === "browsing" ? `On: ${found} device${found === 1 ? "" : "s"} found.` : status.state === "off" ? "Off." : status.message}
        </p>
      )}
      <p className="note">
        A device can also be paired without discovery:{" "}
        <button className="button small quiet" type="button" onClick={openPairDialog}>
          Pair a device
        </button>
      </p>
    </Card>
  );
}

/** Diagnostics: the state of network discovery, the interfaces in use and what was found. */
export function NetworkDiagnosticsCard() {
  const status = useNetworkStatus();
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 5000);
    return () => window.clearInterval(timer);
  }, []);
  const devices = status?.devices ?? [];
  const interfaces = status?.interfaces ?? [];
  const stateText: Record<string, string> = { off: "Off", starting: "Starting", browsing: "Browsing", error: "Failed" };

  return (
    <Card className="span-12" title="Network discovery" subtitle={status?.message ?? "Needs the host backend."}>
      {status && (
        <Metrics>
          <Metric label="State" hint={status.state === "off" ? "Nothing is sent or listened for." : "Service type _uberdisplay._tcp"}>
            {stateText[status.state] ?? status.state}
          </Metric>
          <Metric label="Interfaces" hint={interfaces.map((entry) => `${entry.name}: ${entry.addresses.join(", ")}`).join("; ") || undefined}>
            {status.state === "off" ? "Not in use" : interfaces.length}
          </Metric>
          <Metric label="Devices found" hint={`${status.rejected ?? 0} malformed announcements ignored`}>
            {devices.length}
          </Metric>
          {devices.map((device) => (
            <Metric
              key={device.id}
              label={device.name}
              hint={`${device.address}:${device.port}${device.savedId ? ", saved" : ", not saved"}${device.usbSerial ? ", also on USB" : ""}`}
            >
              Last seen {agoText(device.lastSeenMs, now)}
            </Metric>
          ))}
        </Metrics>
      )}
    </Card>
  );
}
