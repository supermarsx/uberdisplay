"use client";

// Devices: every saved device and every detected one, each on its own tab.
//
// The data is the host's own device list (`list_devices` and the `devices-changed` event;
// shapes in pc/src-tauri/src/devices.rs). Nothing is kept or invented here. Several devices
// can be connected at once and all of them can send keyboard, touch and pen input, but the
// display streams to one device at a time: the active one. A device's settings are on its
// own page (app/device/page.tsx); the cards here stay short.

import Link from "next/link";
import { useCallback, useEffect, useRef, useState } from "react";
import ConnectionFields, { useUsbDevices } from "./components/ConnectionFields";
import {
  deviceHref,
  endpointOf,
  OpenAppButton,
  overrideCount,
  reasonOf,
  routeOf,
  STATE,
  USB_MODE_SHORT,
  usbDialable,
  usbModeOptions,
  usbStateOf,
  useDeviceActions,
} from "./components/DeviceCommon";
import { DisabledReason, InlineError, StaleMark } from "./components/Failure";
import { Notice } from "./components/Notice";
import { Tabs } from "./components/Tabs";
import { useToast } from "./components/Toast";
import { NetworkDeviceCard, offeredNetworkDevices, useNetworkStatus } from "./components/NetworkDevices";
import { CableOnlyCard } from "./components/CableOnlyDevices";
import { openPairDialog } from "./lib/discovery";
import { Hourglass, Card, Check, EmptyState, Field, FieldGroup, Loading, Metric, NumberField, PageHeader, Select, Status } from "./components/ui";
import { useHost, useLingering } from "./lib/host";
import { describeError, invoke } from "./lib/tauri";
import {
  defaultConnectParams,
  fallbackUsbModes,
  type ConnectParams,
  type DeviceView,
  type InputPermissions,
  type ProfileSummary,
  type UsbPresence,
  type UsbStatus,
} from "./lib/types";

// ---- One detected device that is not added yet ------------------------------------------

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
  const commitPort = async (next: number) => {
    setPort(String(next));
    if (next === usb.devicePort) {
      return;
    }
    try {
      await invoke("set_usb_device_port", { serial: usb.serial, port: next });
      host.refreshDevices();
    } catch (err) {
      toast(describeError(err, "Unable to set the device port."), "error", { error: err, what: "Unable to set the device port." });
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
              <NumberField
                aria-label="Device port"
                value={portValid ? portNumber : null}
                min={1}
                max={65535}
                invalid={!portValid}
                onCommit={(next) => {
                  if (next !== null) {
                    void commitPort(next);
                  }
                }}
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

// ---- One saved device -------------------------------------------------------------------

function DeviceCard({
  device,
  streamingTo,
  leaving,
  paired,
  highlighted,
}: {
  device: DeviceView;
  streamingTo: DeviceView | null;
  leaving?: boolean;
  /** Paired with this PC by QR code. */
  paired?: boolean;
  /** Just added: drawn with a gold outline for a moment. */
  highlighted?: boolean;
}) {
  const { status } = useHost();
  const actions = useDeviceActions(device);
  const { busy } = actions;
  const element = useRef<HTMLLIElement>(null);

  // A card that was just added is brought into view.
  useEffect(() => {
    if (highlighted) {
      element.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    }
  }, [highlighted]);

  const connected = device.state === "connected";
  const trying = device.state === "connecting" || device.state === "waiting";
  const streamingHere = connected && device.active.display;
  const state = STATE[device.state] ?? STATE.offline;
  const reason = reasonOf(device);
  const canDial = routeOf(device) !== null;
  const cable = device.usb ?? null;
  const own = overrideCount(device);

  return (
    <li ref={element} className={`device${connected ? " live" : ""}${leaving ? " leaving" : ""}${highlighted ? " fresh" : ""}`}>
      <div className="device-head">
        <div className="device-name">
          <h3>
            <Link className="device-link" href={deviceHref(device.id)}>
              {device.name}
            </Link>
          </h3>
          <span key={state.label} className="status changes">
            {state.tone === "busy" ? <Hourglass size={16} /> : <span className={`dot ${state.tone}`} aria-hidden="true" />}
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
          {device.namePendingPush && <p className="note device-reason">The new name has not reached the device yet.</p>}
        </div>
        <div className="actions">
          {connected && !streamingHere && (
            <button
              className="button small primary"
              type="button"
              disabled={busy !== null}
              title={streamingTo ? `The display streams to one device at a time. This moves it from ${streamingTo.name}.` : undefined}
              onClick={actions.streamHere}
            >
              {busy === "stream" && <Hourglass size={16} gold={false} />} {busy === "stream" ? "Starting" : "Stream here"}
            </button>
          )}
          {streamingHere && (
            <button className="button small" type="button" disabled={busy !== null} onClick={actions.stopStream}>
              Stop stream
            </button>
          )}
          {connected || trying ? (
            <button className="button small" type="button" disabled={busy !== null} onClick={actions.disconnect}>
              {trying ? "Stop trying" : "Disconnect"}
            </button>
          ) : (
            <DisabledReason reason={canDial ? null : "No address or USB connection is saved."}>
              <button className="button small primary" type="button" disabled={busy !== null || !canDial} onClick={actions.connect}>
                {busy === "connect" && <Hourglass size={16} gold={false} />} {busy === "connect" ? "Connecting" : "Connect"}
              </button>
            </DisabledReason>
          )}
          <Link className="button small" href={deviceHref(device.id)} aria-label={`Settings for ${device.name}`}>
            Settings
          </Link>
        </div>
      </div>

      {actions.failed && (
        <InlineError
          what={`Could not ${actions.failed.what}.`}
          error={actions.failed.error}
          onRetry={actions.failed.retry}
          retryLabel="Try again"
          retrying={busy !== null}
          onDismiss={actions.clearFailed}
        />
      )}

      <dl className="device-facts">
        <Metric label="Connection" hint={!canDial ? "Add the address in this device's settings to connect" : undefined}>
          {endpointOf(device)}
        </Metric>
        <Metric label="Device" hint={device.screen ? `${device.screen.width} × ${device.screen.height}${device.refreshHz ? `, ${device.refreshHz} Hz` : ""}` : undefined}>
          {device.model ?? "—"}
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
        <Metric label="Settings" hint={connected ? undefined : `Last seen: ${device.lastSeen ?? "never connected"}`}>
          {own === 0 ? "Follows the defaults" : `${own} of its own`}
        </Metric>
      </dl>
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

type DevicesTab = "saved" | "available";
const TAB_KEY = "uberdisplay.devices.tab";

/** The tab chosen earlier in this session, if any. */
const rememberedTab = (): DevicesTab | null => {
  try {
    const value = window.sessionStorage.getItem(TAB_KEY);
    return value === "saved" || value === "available" ? value : null;
  } catch (_error) {
    return null;
  }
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
  const usbOffered = availableDevices.filter((device) => !device.usb || !mergedSerials.has(device.usb.serial));
  const availableRows = useLingering(usbOffered, (device) => device.id);
  // On the cable without USB debugging, or found over USB tethering; adb's rows win by serial.
  const cableOnly = (usbStatus?.cableOnly ?? []).filter((device) => !device.serial || !mergedSerials.has(device.serial));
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
  // "loading" until the first read of the list answers; "failed" when it did not.
  const [firstRead, setFirstRead] = useState<"loading" | "done" | "failed">("loading");
  const [working, setWorking] = useState<string | null>(null);
  const [profile, setProfile] = useState<ProfileSummary | null>(null);
  const loaded = firstRead === "done";

  // ---- Tabs ----
  // Until a tab is chosen (now or earlier in this session) the view opens on Saved when there
  // is a saved device and on Available when there is none.
  const [chosenTab, setChosenTab] = useState<DevicesTab | null>(null);
  useEffect(() => {
    setChosenTab(rememberedTab());
  }, []);
  const tab: DevicesTab = chosenTab ?? (devices.length > 0 || !loaded ? "saved" : "available");
  const chooseTab = useCallback((next: DevicesTab) => {
    setChosenTab(next);
    try {
      window.sessionStorage.setItem(TAB_KEY, next);
    } catch (_error) {
      // The choice then lasts until the view is left.
    }
  }, []);

  // A saved device that appears after the first read was just added: show it. The last one
  // being removed leaves nothing to show on Saved, so the view moves to Available.
  const [freshId, setFreshId] = useState<string | null>(null);
  const knownSaved = useRef<Set<string> | null>(null);
  const savedIds = devices.map((device) => device.id).join("|");
  useEffect(() => {
    if (!loaded) {
      return;
    }
    const now = new Set(devices.map((device) => device.id));
    const before = knownSaved.current;
    knownSaved.current = now;
    if (!before) {
      return;
    }
    const added = devices.find((device) => !before.has(device.id));
    if (added) {
      chooseTab("saved");
      setFreshId(added.id);
    } else if (now.size === 0 && before.size > 0) {
      chooseTab("available");
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [savedIds, loaded]);
  useEffect(() => {
    if (!freshId) {
      return;
    }
    const timer = setTimeout(() => setFreshId(null), 2600);
    return () => clearTimeout(timer);
  }, [freshId]);

  // The dot on Available: a device that was detected while the other tab was showing.
  const offeredIds = [...usbOffered.map((device) => device.id), ...networkOffered.map((device) => device.id)];
  const offeredKey = offeredIds.join("|");
  const seenOffered = useRef<Set<string> | null>(null);
  const [unseen, setUnseen] = useState(false);
  useEffect(() => {
    if (!loaded) {
      return;
    }
    if (tab === "available" || seenOffered.current === null) {
      // Everything listed while Available is showing (or at the first read) counts as seen.
      seenOffered.current = new Set(offeredIds);
      setUnseen(false);
      return;
    }
    const seen = seenOffered.current;
    setUnseen(offeredIds.some((id) => !seen.has(id)));
    // Ids that are gone are forgotten, so a device that comes back counts as new again.
    seenOffered.current = new Set(Array.from(seen).filter((id) => offeredIds.includes(id)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [offeredKey, tab, loaded]);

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

  const { refreshDevices } = host;
  const readList = useCallback(async () => {
    setFirstRead((current) => (current === "done" ? current : "loading"));
    const list = await refreshDevices();
    setFirstRead((current) => (list ? "done" : current === "done" ? current : "failed"));
    return list;
  }, [refreshDevices]);
  useEffect(() => {
    void readList();
  }, [readList]);
  // The shared timer keeps reading; when it gets through, a failed first read is over.
  useEffect(() => {
    if (firstRead === "failed" && !host.stale.has("devices") && backend === "online") {
      setFirstRead("done");
    }
  }, [firstRead, host.stale, backend]);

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

  /** One page action at a time: a second click while one runs does nothing. */
  const once = async (name: string, action: () => Promise<void>) => {
    if (working) {
      return;
    }
    setWorking(name);
    try {
      await action();
    } finally {
      setWorking(null);
    }
  };

  const handleRefresh = () =>
    once("refresh", async () => {
      const list = await readList();
      host.refreshAvailable();
      if (list) {
        toast("Device list refreshed.", "success");
      } else {
        toast("Unable to refresh devices. The list shown is the last one that was read.", "error");
      }
    });

  const handleConnectAll = () =>
    once("connect-all", async () => {
      try {
        const list = await invoke<DeviceView[]>("connect_all_devices");
        setDevices(list ?? []);
        toast("Connecting every saved device.", "info");
      } catch (err) {
        toast(describeError(err, "Unable to connect the devices."), "error", { error: err, what: "Unable to connect the devices." });
      }
    });

  const lookAgain = () =>
    once("look", async () => {
      try {
        await invoke("refresh_usb_devices");
      } catch (_error) {
        // The plain refresh below still runs.
      }
      await Promise.all([host.refreshAvailable(), host.refreshDevices()]);
    });

  const closeDialog = () => {
    setAdding(false);
    setForm(initialForm);
  };

  const handleAdd = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const andConnect = (event.nativeEvent as SubmitEvent).submitter?.getAttribute("data-intent") === "connect";
    const overUsb = form.params.transport === "usb";
    const known = new Set(devices.map((device) => device.id));
    if (busy) {
      return;
    }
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
      if (saved) {
        chooseTab("saved");
        setFreshId(saved.id);
      }
      if (andConnect && saved) {
        try {
          const connected = await invoke<DeviceView[]>("connect_device", { deviceId: saved.id });
          setDevices(connected ?? []);
          toast(`Connected to ${saved.name}.`, "success");
        } catch (err) {
          toast(describeError(err, `Unable to connect to ${saved.name}.`), "error", { error: err, what: `Unable to connect to ${saved.name}.` });
          host.refreshDevices();
        }
      }
    } catch (err) {
      toast(describeError(err, "Unable to save the device."), "error", { error: err, what: "Unable to save the device." });
    } finally {
      setBusy(false);
    }
  };

  const streamingTo = activeDevice?.state === "connected" && activeDevice.active.display ? activeDevice : null;
  const others = connectedDevices.filter((device) => device.id !== streamingTo?.id);
  const canAdd = form.params.transport === "usb" || Boolean(form.params.host.trim());
  const offlineCount = devices.filter((device) => device.state === "offline" || device.state === "error").length;
  const hostInputOff = inputStatus ? !inputStatus.settings.enableInput : false;

  const availableCount = usbOffered.length + networkOffered.length + cableOnly.length;
  const listStale = host.stale.has("devices") && firstRead === "done";
  const availableStale = host.stale.has("available");

  return (
    <>
      <PageHeader
        eyebrow="Devices"
        title="Devices"
        lede="Every device this host knows, how it is reached, and what it is doing right now."
      >
        <button className="button quiet" type="button" disabled={working !== null} onClick={handleRefresh}>
          {working === "refresh" && <Hourglass size={16} gold={false} />} Refresh
        </button>
        <DisabledReason reason={devices.length === 0 ? "No saved devices." : offlineCount === 0 ? "Every saved device is connected or connecting." : null}>
          <button className="button" type="button" disabled={offlineCount === 0 || working !== null} onClick={handleConnectAll}>
            Connect all
          </button>
        </DisabledReason>
        <button className="button" type="button" onClick={openPairDialog}>
          Pair a device
        </button>
        <button className="button primary" type="button" onClick={() => setAdding(true)}>
          Add device
        </button>
      </PageHeader>

      {devices.length > 0 && (
        <Notice
          id="devices.streaming"
          stateKey={`${streamingTo ? "streaming" : connectedDevices.length > 0 ? "connected" : "none"}/${hostInputOff ? "inputOff" : "inputOn"}`}
          tone={streamingTo ? "ok" : "info"}
          dismiss="forever"
          title={streamingTo ? `Streaming to ${streamingTo.name}.` : connectedDevices.length > 0 ? "Connected, not streaming." : "No device connected."}
        >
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
        </Notice>
      )}

      <Tabs<DevicesTab>
        label="Devices"
        value={tab}
        onChange={chooseTab}
        tabs={[
          { value: "saved", label: "Saved devices", count: devices.length },
          {
            value: "available",
            label: "Available devices",
            count: availableCount,
            dot: unseen && tab !== "available",
            dotLabel: "A new device was detected",
          },
        ]}
      >
        {tab === "saved" ? (
          <section className="card" aria-busy={firstRead === "loading" || undefined}>
            <div className="card-header">
              <div>
                <h2>
                  Saved devices {listStale && <StaleMark />}
                </h2>
                {backend === "online" && loaded && (
                  <p>
                    {devices.length} saved, {connectedDevices.length} connected
                  </p>
                )}
              </div>
            </div>

            {firstRead === "loading" && <Loading>Reading the device list</Loading>}

            {firstRead === "failed" && (
              <InlineError
                what="The device list could not be read."
                error={host.backendError ?? "The host did not answer."}
                onRetry={() => void readList()}
              />
            )}

            {listStale && (
              <InlineError
                severity="warning"
                what="The device list could not be refreshed."
                error={host.backendError ?? "The host did not answer the last read."}
                stale
                onRetry={() => void readList()}
              />
            )}

            {loaded && devices.length === 0 && (
              <EmptyState
                title="No devices yet"
                actions={
                  <>
                    <button className="button primary" type="button" onClick={() => chooseTab("available")}>
                      Show available devices
                    </button>
                    <button className="button" type="button" onClick={() => setAdding(true)}>
                      Add by address
                    </button>
                    <Link className="button quiet" href="/session">
                      Connect once from Session
                    </Link>
                  </>
                }
              >
                Open UberDisplay on the device, then plug it in and add it from Available devices, or add it here with
                the address it shows. Saved devices keep their own name, input permissions and display.
              </EmptyState>
            )}

            {savedRows.length > 0 && (
              <ul className="device-list">
                {savedRows.map(({ item, leaving }) => (
                  <DeviceCard
                    key={item.id}
                    device={item}
                    streamingTo={streamingTo}
                    leaving={leaving}
                    highlighted={item.id === freshId}
                    paired={!!item.deviceUid && pairedIds.includes(item.deviceUid.toLowerCase())}
                  />
                ))}
              </ul>
            )}
          </section>
        ) : (
          <section className="card">
            <div className="card-header">
              <div>
                <h2>
                  Available devices {availableStale && <StaleMark />}
                </h2>
                {backend === "online" && (
                  <p>
                    {availableCount > 0
                      ? `${availableCount} detected and not added yet`
                      : "Detected devices that are not added yet appear here by themselves"}
                  </p>
                )}
              </div>
              <div className="actions">
                <button className="button small quiet" type="button" disabled={working !== null} onClick={lookAgain}>
                  {working === "look" && <Hourglass size={16} gold={false} />} Look again
                </button>
              </div>
            </div>

            {availableStale && (
              <InlineError
                severity="warning"
                what="What is detected could not be refreshed."
                error={host.backendError ?? "The host did not answer the last read."}
                stale={available !== null}
                onRetry={() => void lookAgain()}
              />
            )}

            {usbStatus && (usbStatus.adb.state === "missing" || usbStatus.adb.state === "error") && (
              <p className="note error" role="status">
                {usbStatus.adb.state === "missing" ? "USB detection through adb is off: " : "USB detection through adb is failing: "}
                {usbStatus.adb.message} Devices on the network are still listed.
              </p>
            )}

            {availableRows.length + networkRows.length + cableOnly.length > 0 ? (
              <ul className="device-list">
                {availableRows.map(({ item, leaving }) =>
                  item.usb ? <AvailableCard key={item.id} device={item} usbStatus={usbStatus} leaving={leaving} /> : null
                )}
                {cableOnly.map((device) => (
                  <CableOnlyCard key={device.id} device={device} />
                ))}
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
                Plug a device in with a USB cable, unlock it and allow USB debugging when it asks: it shows up here
                within a few seconds, with Add and Add and connect. To find devices on the network, turn discovery on at
                both ends: &quot;Find devices on the network automatically&quot; in Settings here and &quot;Announce this
                device on the network&quot; on the device. Or pair a device by QR code. Devices already added are on the
                Saved devices tab, not here.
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
          </section>
        )}
      </Tabs>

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
