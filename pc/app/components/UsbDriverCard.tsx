"use client";

// The "USB driver" section of the Driver view: the state of the USB filter driver and of the
// accessory WinUSB driver, the mode of every attached Android device, the driver's settings
// (when it is present) and the two explicit actions that change a device's USB mode.

import { useCallback, useEffect, useState } from "react";
import { useToast } from "./Toast";
import { Card, Check, EmptyState, Field, Hourglass, Loading, Metric, Metrics, Select, Status, type Tone } from "./ui";
import { describeError, invoke } from "../lib/tauri";

type ModeAvailability = { available: boolean; note: string };

type CableDevice = {
  serial?: string | null;
  usbId: string;
  name?: string | null;
  mode: "normal" | "normalDebugging" | "accessory" | "accessoryDebugging";
  modeLabel: string;
  filtered: boolean;
  canSwitch: boolean;
  switchNote: string;
  canReturn: boolean;
  accessory: ModeAvailability;
};

type DriverConfig = {
  enabled: boolean;
  autoSwitchOnAttach: boolean;
  allowedVendorIds: string[];
  defaultMode: "unset" | "debugBridge" | "accessory";
  logLevel: "off" | "error" | "warn" | "info" | "verbose";
};

type UsbDriverStatus = {
  filter: {
    service: "notApplicable" | "notInstalled" | "stopped" | "running" | "unknown";
    serviceDetail?: string | null;
    answering: boolean;
    version?: string | null;
    abi?: string | null;
    enabled?: boolean | null;
    autoSwitch?: boolean | null;
    attachedDevices?: number | null;
    controlError?: string | null;
    filteredNodes: number;
  };
  accessoryDriver: { state: "notNeeded" | "bound" | "missing" | "installedEarlier" | "unknown"; message: string };
  adbServerPids: number[];
  devices: CableDevice[];
  config?: DriverConfig | null;
  configError?: string | null;
  tethers: Array<{ interface: string; kind: string; up: boolean; deviceAddress?: string | null; usbSerial?: string | null }>;
  busError?: string | null;
  installNote: string;
  switchNote: string;
};

const SERVICE_TEXT: Record<UsbDriverStatus["filter"]["service"], [Tone, string]> = {
  notApplicable: ["idle", "Not used on this system"],
  notInstalled: ["idle", "Not installed"],
  stopped: ["warn", "Installed, not loaded"],
  running: ["ok", "Running"],
  unknown: ["warn", "Unknown"],
};

const ACCESSORY_TEXT: Record<UsbDriverStatus["accessoryDriver"]["state"], [Tone, string]> = {
  notNeeded: ["ok", "Not needed on this system"],
  bound: ["ok", "Bound"],
  missing: ["danger", "Not bound"],
  installedEarlier: ["ok", "Installed"],
  unknown: ["idle", "Not seen yet"],
};

export default function UsbDriverCard({ backend }: { backend: boolean }) {
  const toast = useToast();
  const [status, setStatus] = useState<UsbDriverStatus | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [config, setConfig] = useState<DriverConfig | null>(null);
  const [vendorIds, setVendorIds] = useState("");

  const load = useCallback(async () => {
    try {
      const next = await invoke<UsbDriverStatus>("usb_driver_status");
      setStatus(next);
      setFailed(null);
      setConfig(next.config ?? null);
      setVendorIds((next.config?.allowedVendorIds ?? []).join(", "));
    } catch (error) {
      setFailed(describeError(error, "Unable to read the USB driver state."));
    }
  }, []);

  useEffect(() => {
    if (backend) void load();
  }, [backend, load]);

  const changeMode = async (device: CableDevice, toAccessory: boolean) => {
    if (!device.serial) return;
    setBusy(`mode:${device.serial}`);
    try {
      await invoke("usb_driver_switch", { serial: device.serial, accessory: toAccessory });
      toast(toAccessory ? "The device is in accessory mode." : "The device is back in normal mode.", "success");
    } catch (error) {
      toast(describeError(error, "Unable to change the device's USB mode."), "error");
    } finally {
      setBusy(null);
      void load();
    }
  };

  const saveConfig = async () => {
    if (!config) return;
    setBusy("config");
    try {
      const saved = await invoke<DriverConfig>("set_usb_driver_config", {
        config: { ...config, allowedVendorIds: vendorIds.split(/[\s,;]+/).filter(Boolean) },
      });
      setConfig(saved);
      setVendorIds(saved.allowedVendorIds.join(", "));
      toast("USB driver settings saved.", "success");
    } catch (error) {
      toast(describeError(error, "Unable to save the USB driver settings."), "error");
    } finally {
      setBusy(null);
    }
  };

  const actions = (
    <button className="button quiet" type="button" disabled={!backend || busy !== null} onClick={() => void load()}>
      Refresh
    </button>
  );

  if (!backend) {
    return (
      <Card className="span-12" title="USB driver" subtitle="Direct USB accessory and the drivers it uses">
        <EmptyState title="Not available in the browser preview">The USB driver state is read by the desktop app.</EmptyState>
      </Card>
    );
  }
  if (!status) {
    return (
      <Card className="span-12" title="USB driver" subtitle="Direct USB accessory and the drivers it uses" actions={actions}>
        {failed ? <p className="note error">{failed}</p> : <Loading>Reading the USB driver state</Loading>}
      </Card>
    );
  }

  const [serviceTone, serviceText] = SERVICE_TEXT[status.filter.service];
  const [accessoryTone, accessoryText] = ACCESSORY_TEXT[status.accessoryDriver.state];
  const driverPresent = status.filter.answering;

  return (
    <Card className="span-12" title="USB driver" subtitle="Direct USB accessory and the drivers it uses" actions={actions}>
      {failed && <p className="note error">{failed}</p>}
      <Metrics>
        <Metric label="USB filter driver" hint={status.filter.serviceDetail ?? undefined}>
          <Status tone={serviceTone}>{serviceText}</Status>
        </Metric>
        <Metric label="Driver version" hint={status.filter.abi ? `Interface ${status.filter.abi}` : undefined}>
          {status.filter.version ?? "—"}
        </Metric>
        <Metric label="Accessory WinUSB driver" hint={status.accessoryDriver.message}>
          <Status tone={accessoryTone}>{accessoryText}</Status>
        </Metric>
        <Metric
          label="adb server"
          hint={status.adbServerPids.length > 0 ? "It holds the adb interface of attached devices." : undefined}
        >
          {status.adbServerPids.length > 0 ? "Running" : "Not running"}
        </Metric>
      </Metrics>
      {!driverPresent && status.filter.service !== "notApplicable" && (
        <>
          {status.filter.controlError && status.filter.service !== "notInstalled" && (
            <p className="note">{status.filter.controlError}</p>
          )}
          <p className="note">{status.installNote}</p>
        </>
      )}
      {status.busError && <p className="note error">The USB bus could not be read: {status.busError}</p>}

      <hr className="rule" />
      <h3>Attached devices</h3>
      {status.devices.length === 0 ? (
        <p className="note">No Android device is attached over USB.</p>
      ) : (
        <div className="stack">
          {status.devices.map((device) => {
            const key = device.serial ?? device.usbId;
            const working = busy === `mode:${device.serial}`;
            const inAccessory = device.mode === "accessory" || device.mode === "accessoryDebugging";
            return (
              <div key={key} className="stack">
                <Metrics>
                  <Metric label="Device" hint={`${device.usbId}${device.serial ? `, ${device.serial}` : ", no serial number"}`}>
                    {device.name ?? "Android device"}
                  </Metric>
                  <Metric label="USB mode" hint={device.filtered ? "The filter driver is attached." : undefined}>
                    {device.modeLabel}
                  </Metric>
                  <Metric label="Direct USB accessory" hint={device.accessory.note}>
                    <Status tone={device.accessory.available ? "ok" : "idle"}>
                      {device.accessory.available ? "Available" : "Not available"}
                    </Status>
                  </Metric>
                </Metrics>
                <div className="actions">
                  {inAccessory ? (
                    <button
                      className="button"
                      type="button"
                      disabled={!device.canReturn || busy !== null}
                      title={device.canReturn ? undefined : "Needs the USB filter driver. Without it, unplug the cable and plug it in again."}
                      onClick={() => void changeMode(device, false)}
                    >
                      {working && <Hourglass size={16} gold={false} />} Return to normal mode
                    </button>
                  ) : (
                    <button
                      className="button"
                      type="button"
                      disabled={!device.canSwitch || busy !== null}
                      title={device.switchNote}
                      onClick={() => void changeMode(device, true)}
                    >
                      {working && <Hourglass size={16} gold={false} />} Switch to accessory mode
                    </button>
                  )}
                </div>
              </div>
            );
          })}
          <p className="note">{status.switchNote}</p>
        </div>
      )}

      {status.tethers.length > 0 && (
        <>
          <hr className="rule" />
          <h3>USB tethering adapters</h3>
          <Metrics>
            {status.tethers.map((link) => (
              <Metric key={link.interface} label={link.interface} hint={`${link.kind}${link.usbSerial ? `, ${link.usbSerial}` : ""}`}>
                {link.up ? (link.deviceAddress ? `Up, device at ${link.deviceAddress}` : "Up, device address not known") : "Down"}
              </Metric>
            ))}
          </Metrics>
        </>
      )}

      {driverPresent && (
        <>
          <hr className="rule" />
          <h3>Driver settings</h3>
          {status.configError && <p className="note error">{status.configError}</p>}
          {config && (
            <div className="stack">
              <div className="checks">
                <Check
                  label="Driver enabled"
                  checked={config.enabled}
                  disabled={busy !== null}
                  onChange={(checked) => setConfig({ ...config, enabled: checked })}
                />
                <Check
                  label="Switch an allowed device to accessory mode when it is attached"
                  checked={config.autoSwitchOnAttach}
                  disabled={busy !== null}
                  onChange={(checked) => setConfig({ ...config, autoSwitchOnAttach: checked })}
                />
              </div>
              <Field label="Allowed vendor ids" hint="Four hexadecimal digits each, separated by commas; at most 16. The driver switches only devices of these vendors.">
                <input
                  className="input mono"
                  value={vendorIds}
                  disabled={busy !== null}
                  onChange={(event) => setVendorIds(event.target.value)}
                  placeholder="04e8, 18d1"
                />
              </Field>
              <Field label="Default mode" hint="What the driver prefers for a device that has no preference of its own.">
                <Select
                  value={config.defaultMode}
                  disabled={busy !== null}
                  onChange={(value) => setConfig({ ...config, defaultMode: value })}
                  options={[
                    { value: "unset", label: "Not set" },
                    { value: "debugBridge", label: "Normal mode (debugging bridge)" },
                    { value: "accessory", label: "Accessory mode" },
                  ]}
                />
              </Field>
              <Field label="Log level">
                <Select
                  value={config.logLevel}
                  disabled={busy !== null}
                  onChange={(value) => setConfig({ ...config, logLevel: value })}
                  options={[
                    { value: "off", label: "Off" },
                    { value: "error", label: "Errors" },
                    { value: "warn", label: "Warnings" },
                    { value: "info", label: "Information" },
                    { value: "verbose", label: "Everything" },
                  ]}
                />
              </Field>
              <div className="actions">
                <button className="button" type="button" disabled={busy !== null} onClick={() => void saveConfig()}>
                  {busy === "config" && <Hourglass size={16} gold={false} />} Save driver settings
                </button>
              </div>
            </div>
          )}
        </>
      )}
    </Card>
  );
}
