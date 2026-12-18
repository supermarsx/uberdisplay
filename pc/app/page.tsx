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
import { useToast } from "./components/Toast";
import { Card, Check, EmptyState, Field, FieldGroup, Loading, Metric, PageHeader, Status, type Tone } from "./components/ui";
import { useHost } from "./lib/host";
import { describeError, invoke } from "./lib/tauri";
import {
  defaultConnectParams,
  type CodecSelection,
  type ConnectParams,
  type DeviceView,
  type DisplayInfo,
  type InputPermissions,
  type ProfileSummary,
} from "./lib/types";

const DEFAULT_STREAM = { width: 2560, height: 1600 };

const STATE: Record<DeviceView["state"], { tone: Tone; label: string }> = {
  connected: { tone: "ok", label: "Connected" },
  connecting: { tone: "busy", label: "Connecting" },
  waiting: { tone: "warn", label: "Waiting for the tablet" },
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
      return "The tablet turned this PC away. Approve this PC on the tablet.";
    case "notListening":
      return "Open a session screen on the tablet.";
    default:
      return device.stateReason ?? null;
  }
};

const endpointOf = (device: DeviceView): string => {
  if (device.transport === "usb") {
    return `USB (adb), ${device.adbSerial || "the only attached device"}, port ${device.port}`;
  }
  return device.address ? `Wi-Fi or Ethernet, ${device.address}:${device.port}` : "Wi-Fi or Ethernet, no address saved";
};

const inputNames = (permissions: InputPermissions): string[] =>
  permissions.enableInput
    ? ([
        permissions.keyboard ? "keyboard" : null,
        permissions.touch ? "touch" : null,
        permissions.pen ? "pen" : null,
      ].filter(Boolean) as string[])
    : [];

const PROFILE_STATUS: Record<string, string> = {
  unsupported: "Not supported by this tablet's app",
  idle: "Not synced yet",
  disabled: "Sync is off for this device",
  deviceDisabled: "Sync is switched off on the tablet",
  receiving: "Receiving the tablet's profile",
  sending: "Sending the profile to the tablet",
  requested: "Asked the tablet for its profile",
  inSync: "In sync",
  rejected: "The tablet rejected the profile",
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
}: {
  device: DeviceView;
  displays: DisplayInfo[];
  streamingTo: DeviceView | null;
}) {
  const host = useHost();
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
  const allowed = inputNames(device.inputPermissions);
  const effective = inputNames(device.effectivePermissions);
  const hostSwitches = inputStatus?.settings;
  const narrowedByHost = allowed.length > effective.length;
  const syncSupported = device.capabilities.profileSync;
  const canDial = device.transport === "usb" || Boolean(device.address);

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

  const setPermission = (key: keyof InputPermissions) => (checked: boolean) =>
    run(
      "permissions",
      "set_device_input_permissions",
      { permissions: { ...device.inputPermissions, [key]: checked } },
      null,
      "Unable to update this device's input permissions."
    );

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
      const list = await invoke<DeviceView[]>("set_active_device", { deviceId: device.id });
      setDevices(list ?? []);
      const width = device.screen?.width || DEFAULT_STREAM.width;
      const height = device.screen?.height || DEFAULT_STREAM.height;
      const selection = await invoke<CodecSelection>("configure_device_session", {
        deviceId: device.id,
        width,
        height,
        hostWidth: width,
        hostHeight: height,
        encoderId: defaultConnectParams.encoderId,
      });
      await host.startSession();
      toast(`Streaming to ${device.name} at ${width} × ${height}, ${selection.codecName}.`, "success");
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
    <li className={`device${connected ? " live" : ""}`}>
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
          <Status tone={state.tone}>{state.label}</Status>
          {streamingHere && <span className="tag on">Streaming here</span>}
          {device.isActive && !streamingHere && <span className="tag">Active device</span>}
          {reason && <p className={`note device-reason${device.state === "error" ? " error" : ""}`}>{reason}</p>}
          {device.namePendingPush && (
            <p className="note device-reason">The new name has not reached the tablet yet.</p>
          )}
          {connected && device.reportsIdentity && !device.capabilities.setName && (
            <p className="note device-reason">
              Names set here stay on this PC. Update the tablet app to rename the tablet from here.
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
          label="Tablet"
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
          <div className="form-grid">
            <FieldGroup
              label="Input this device may send"
              wide
              hint={
                <>
                  In effect now: {effective.length > 0 ? effective.join(", ") : "nothing"}.
                  {narrowedByHost && (
                    <>
                      {" "}
                      {hostSwitches && !hostSwitches.enableInput
                        ? "The host-wide master switch is off."
                        : "The host-wide switches allow less than this."}{" "}
                      Change them on the <Link href="/input">Input</Link> view.
                    </>
                  )}
                </>
              }
            >
              <Check
                label="Enable input"
                checked={device.inputPermissions.enableInput}
                disabled={busy === "permissions"}
                onChange={setPermission("enableInput")}
              />
              <Check
                label="Keyboard"
                checked={device.inputPermissions.keyboard}
                disabled={busy === "permissions"}
                onChange={setPermission("keyboard")}
              />
              <Check
                label="Touch"
                checked={device.inputPermissions.touch}
                disabled={busy === "permissions"}
                onChange={setPermission("touch")}
              />
              <Check
                label="Pen"
                checked={device.inputPermissions.pen}
                disabled={busy === "permissions"}
                onChange={setPermission("pen")}
              />
            </FieldGroup>

            <Field label="Touch and pen map onto" hint="The display this device's touch and pen land on.">
              <select
                className="input"
                value={device.targetDisplayId ?? ""}
                disabled={busy === "display"}
                onChange={(event) =>
                  run(
                    "display",
                    "set_device_target_display",
                    { displayId: event.target.value || null },
                    "Target display updated.",
                    "Unable to set the target display."
                  )
                }
              >
                <option value="">The session&apos;s display</option>
                {/* A saved display stays selectable while it is unplugged */}
                {device.targetDisplayId && !displays.some((display) => display.id === device.targetDisplayId) && (
                  <option value={device.targetDisplayId}>{device.targetDisplayId} (not detected)</option>
                )}
                {displays.map((display) => (
                  <option key={display.id} value={display.id}>
                    {display.name || display.id} ({display.width}x{display.height}@{display.refreshHz}Hz)
                  </option>
                ))}
              </select>
            </Field>

            <FieldGroup label="Connecting" hint="Connects when the host starts, and reconnects when the link drops.">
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

            <FieldGroup
              label="Profile sync"
              hint={
                !device.reportsIdentity
                  ? "Whether this tablet can sync is known once it connects with an up-to-date app."
                  : !syncSupported
                    ? "Update the tablet app to sync profiles from here."
                    : `${PROFILE_STATUS[device.profile.status] ?? device.profile.status}${
                        device.profile.error ? `: ${device.profile.error}` : ""
                      }.`
              }
            >
              <Check
                label="Sync profile with this device"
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
                    ? "This tablet's app does not support profile sync."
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

          <form className="stack" onSubmit={handleEndpointSave}>
            <h4 className="subhead">How to reach it</h4>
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
        lede="Every tablet this host knows, how it is reached, and what it is doing right now."
      >
        <button className="button quiet" type="button" onClick={handleRefresh}>
          Refresh
        </button>
        <button className="button" type="button" disabled={offlineCount === 0} onClick={handleConnectAll}>
          Connect all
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
              : " Other connected tablets keep working as keyboard, macro pad, touch and pen input."}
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
            Open UberDisplay on the tablet, then add it here with the address it shows, or plug it in and choose USB.
            Saved devices keep their own name, input permissions and display.
          </EmptyState>
        )}

        {devices.length > 0 && (
          <ul className="device-list">
            {devices.map((device) => (
              <DeviceCard key={device.id} device={device} displays={displays} streamingTo={streamingTo} />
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
          <Status tone={status.transport.aoapAttached ? "ok" : "idle"}>
            {status.transport.aoapAttached ? "USB accessory attached" : "No USB accessory"}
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
            : "No synced profile is stored on this PC yet. It arrives from a tablet with profile sync on."}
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
            <p>The tablet shows its address in the UberDisplay app. A device the host already knows is updated.</p>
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
