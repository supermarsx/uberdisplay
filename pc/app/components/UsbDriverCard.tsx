"use client";

// The "USB driver" section of the Driver view: the state of the USB filter driver and of the
// accessory WinUSB driver, the mode of every attached Android device, the driver's settings
// (when it is present) and the two explicit actions that change a device's USB mode. At the top,
// the parts USB connections need (platform tools, adb server, accessory WinUSB driver, USB
// filter driver, virtual display driver) with their state and what can be done about each.

import { useCallback, useEffect, useState } from "react";
import { ActionIcon, type Action } from "./ActionIcons";
import { InlineError } from "./Failure";
import { Notice } from "./Notice";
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
  const [failed, setFailed] = useState<unknown>(null);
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
      setFailed(error);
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
      toast(describeError(error, "Unable to change the device's USB mode."), "error", { error: error, what: "Unable to change the device's USB mode." });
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
      toast(describeError(error, "Unable to save the USB driver settings."), "error", { error: error, what: "Unable to save the USB driver settings." });
    } finally {
      setBusy(null);
    }
  };

  const actions = (
    <button className="button quiet" type="button" disabled={!backend || busy !== null} onClick={() => void load()}>
      <ActionIcon action="refresh" /> Refresh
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
        {failed !== null ? (
          <InlineError what="The USB driver state could not be read." error={failed} onRetry={() => void load()} />
        ) : (
          <Loading>Reading the USB driver state</Loading>
        )}
      </Card>
    );
  }

  const [serviceTone, serviceText] = SERVICE_TEXT[status.filter.service];
  const [accessoryTone, accessoryText] = ACCESSORY_TEXT[status.accessoryDriver.state];
  const driverPresent = status.filter.answering;

  return (
    <Card className="span-12" title="USB driver" subtitle="Direct USB accessory and the drivers it uses" actions={actions}>
      {failed !== null && <InlineError what="The USB driver state could not be refreshed." error={failed} onRetry={() => void load()} stale />}
      <UsbComponents onChanged={() => void load()} />
      <hr className="rule" />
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
      </Metrics>
      {!driverPresent && status.filter.service !== "notApplicable" && (
        <Notice id="usb.filterDriver" stateKey={status.filter.service} tone="warning" title={`USB filter driver: ${serviceText.toLowerCase()}`}>
          {status.filter.controlError && status.filter.service !== "notInstalled" ? `${status.filter.controlError} ` : ""}
          {status.installNote}
        </Notice>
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
                      {working ? <Hourglass size={16} gold={false} /> : <ActionIcon action="normalMode" />} Return to normal mode
                    </button>
                  ) : (
                    <button
                      className="button"
                      type="button"
                      disabled={!device.canSwitch || busy !== null}
                      title={device.switchNote}
                      onClick={() => void changeMode(device, true)}
                    >
                      {working ? <Hourglass size={16} gold={false} /> : <ActionIcon action="accessoryMode" />} Switch to accessory mode
                    </button>
                  )}
                </div>
              </div>
            );
          })}
          <Notice id="usb.switchNote" stateKey="explain" dismiss="forever" title="Switching a device to accessory mode">
            {status.switchNote}
          </Notice>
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
                  {busy === "config" ? <Hourglass size={16} gold={false} /> : <ActionIcon action="configure" />} Save driver settings
                </button>
              </div>
            </div>
          )}
        </>
      )}
    </Card>
  );
}

// ---- The parts USB connections need ---------------------------------------------------------

type ComponentAction = {
  id: string;
  label: string;
  needsAdmin: boolean;
  enabled: boolean;
  disabledReason?: string | null;
  /** Shown, and accepted by the owner, before the action runs. */
  confirm?: string | null;
};

type UsbComponent = {
  id: "platformTools" | "adbServer" | "accessoryWinusb" | "usbFilter" | "vdd";
  label: string;
  state: "installed" | "missing" | "running" | "stopped" | "notNeeded" | "unknown";
  stateText: string;
  detail?: string | null;
  actions: ComponentAction[];
};

type ComponentsStatus = { components: UsbComponent[]; elevated: boolean };

/** The icon of each action; two different actions never share one in this card. */
const ACTION_ICON: Record<string, Action> = {
  install: "install",
  update: "update",
  remove: "remove",
  start: "adb",
  stop: "disconnect",
  installSigned: "signingOk",
  installLocal: "signingAlert",
};

const COMPONENT_TONE: Record<UsbComponent["state"], Tone> = {
  installed: "ok",
  running: "ok",
  notNeeded: "ok",
  stopped: "idle",
  missing: "warn",
  unknown: "idle",
};

/** Each part with its state and actions. One action at a time; the list is read again after each. */
function UsbComponents({ onChanged }: { onChanged: () => void }) {
  const toast = useToast();
  const [list, setList] = useState<ComponentsStatus | null>(null);
  const [readError, setReadError] = useState<unknown>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const [failed, setFailed] = useState<{ key: string; what: string; error: unknown } | null>(null);

  const read = useCallback(async () => {
    try {
      setList(await invoke<ComponentsStatus>("usb_components_status"));
      setReadError(null);
    } catch (error) {
      setReadError(error);
    }
  }, []);

  useEffect(() => {
    void read();
  }, [read]);

  const run = async (component: UsbComponent, action: ComponentAction) => {
    const key = `${component.id}:${action.id}`;
    if (busy !== null) return;
    setAsking(null);
    setFailed(null);
    setBusy(key);
    const what = `${action.label} (${component.label})`;
    try {
      setList(await invoke<ComponentsStatus>("usb_component_action", { component: component.id, action: action.id }));
      toast(`${what}: done.`, "success");
    } catch (error) {
      setFailed({ key: component.id, what, error });
      void read();
    } finally {
      setBusy(null);
      onChanged();
    }
  };

  if (!list) {
    return readError !== null ? (
      <InlineError what="The USB parts of this PC could not be read." error={readError} onRetry={() => void read()} />
    ) : (
      <Loading>Reading the USB parts of this PC</Loading>
    );
  }

  return (
    <div className="stack">
      {readError !== null && <InlineError what="The USB parts could not be read again." error={readError} onRetry={() => void read()} stale />}
      <ul className="rows" aria-label="USB parts of this PC">
        {list.components.map((component) => {
          const pending = component.actions.find((action) => asking === `${component.id}:${action.id}`);
          return (
            <li key={component.id}>
              <div className="row-main">
                <span className="row-title">{component.label}</span>
                <Status tone={COMPONENT_TONE[component.state] ?? "idle"}>{component.stateText}</Status>
                {component.detail && <span className="row-meta">{component.detail}</span>}
              </div>
              <div className="actions">
                {component.actions.map((action) => {
                  const key = `${component.id}:${action.id}`;
                  const shield = action.needsAdmin && !list.elevated;
                  return (
                    <span key={action.id} className="disabled-reason" title={action.disabledReason ?? undefined}>
                      <button
                        className={`button small${action.id === "remove" || action.id === "stop" ? " quiet" : ""}`}
                        type="button"
                        disabled={!action.enabled || busy !== null}
                        title={shield ? "Asks for administrator permission" : action.disabledReason ?? undefined}
                        onClick={() => (action.confirm ? setAsking(key) : void run(component, action))}
                      >
                        {busy === key ? <Hourglass size={16} gold={false} /> : <ActionIcon action={ACTION_ICON[action.id] ?? "configure"} admin={shield} />}{" "}
                        {action.label}
                      </button>
                      {!action.enabled && action.disabledReason && <span className="disabled-reason-text">{action.disabledReason}</span>}
                    </span>
                  );
                })}
              </div>
              {pending && (
                <div className="stack" style={{ flexBasis: "100%" }} role="group" aria-label={`Confirm: ${pending.label}`}>
                  <p className="note">{pending.confirm}</p>
                  <div className="actions">
                    <button className="button small primary" type="button" disabled={busy !== null} onClick={() => void run(component, pending)}>
                      <ActionIcon action={ACTION_ICON[pending.id] ?? "configure"} admin={pending.needsAdmin && !list.elevated} /> Go ahead
                    </button>
                    <button className="button small quiet" type="button" onClick={() => setAsking(null)}>
                      Cancel
                    </button>
                  </div>
                </div>
              )}
              {failed?.key === component.id && (
                <div style={{ flexBasis: "100%" }}>
                  <InlineError what={`${failed.what} did not work.`} error={failed.error} onDismiss={() => setFailed(null)} />
                </div>
              )}
            </li>
          );
        })}
      </ul>
      {!list.elevated && (
        <p className="note">
          Buttons with a shield ask for administrator permission: Windows shows its own prompt, and nothing is changed if it is declined.
        </p>
      )}
    </div>
  );
}
