"use client";

// One device's own page: what it is, how it is reached, and every setting it can have a
// value of its own for. Reached from a card on Devices as /device?id=<id>; a section can be
// linked to with #<section> (device, connection, display, stream, input, gestures, pen, sync).
//
// The data is the same list the Devices view shows. Every change is a host command that
// answers with the fresh list, so nothing here is kept apart from what the host has.

import Link from "next/link";
import { useRouter, useSearchParams } from "next/navigation";
import { Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import ConnectionFields, { useUsbDevices } from "../components/ConnectionFields";
import {
  endpointOf,
  inputNames,
  OpenAppButton,
  PROFILE_STATUS,
  reasonOf,
  routeOf,
  STATE,
  toParams,
  USB_MODE_SHORT,
  usbModeOptions,
  usbStateOf,
  useDeviceActions,
} from "../components/DeviceCommon";
import {
  countInputOverrides,
  DeviceSpecifics,
  DisplayCapsDetails,
  DisplayModeRow,
  EncoderSetting,
  FrameRateSetting,
  INPUT_SECTION_KEYS,
  InputSettingsEditor,
  routesText,
  ScalingSetting,
  StreamCodecSettings,
  StreamSizeSetting,
  StreamSummary,
  SyncModeSetting,
  Toggle,
  withoutInputOverrides,
} from "../components/DeviceSettings";
import { DisabledReason, InlineError, StaleMark } from "../components/Failure";
import ScreenPicker, { TEST_PATTERN_ID } from "../components/ScreenPicker";
import { SettingNote, SettingRow, SettingRows, SettingsFilter } from "../components/SettingRow";
import { InputModeSelect } from "../components/InputModeSelect";
import { useToast } from "../components/Toast";
import { Check, EmptyState, Hourglass, Loading, Select } from "../components/ui";
import { useHost } from "../lib/host";
import { invoke } from "../lib/tauri";
import {
  fallbackInputSettings,
  fallbackUsbModes,
  linkSpeedText,
  usbModeText,
  type ConnectParams,
  type DeviceView,
  type InputOverrides,
  type StreamOverrides,
} from "../lib/types";

const SECTIONS = [
  { id: "device", label: "Device" },
  { id: "connection", label: "Connection" },
  { id: "display", label: "Display and virtual display" },
  { id: "stream", label: "Stream" },
  { id: "input", label: "Remote input" },
  { id: "gestures", label: "Touch gestures" },
  { id: "pen", label: "Pen" },
  { id: "sync", label: "Sync" },
] as const;

type SectionId = (typeof SECTIONS)[number]["id"];

const isSet = (value: unknown) => value !== null && value !== undefined;

/** How many settings of each section the device has a value of its own for. */
function sectionCounts(device: DeviceView): Record<SectionId, number> {
  return {
    device: 0,
    connection: (device.usbModeSetting ? 1 : 0) + (device.preferredRoute && device.preferredRoute !== "auto" ? 1 : 0),
    display: device.displayMode ? 1 : 0,
    stream:
      Object.entries((device.streamOverrides ?? {}) as StreamOverrides).filter(([key, value]) => key !== "inputMode" && isSet(value)).length +
      (device.targetDisplayId ? 1 : 0),
    input: countInputOverrides(device.inputOverrides, INPUT_SECTION_KEYS.input) + (isSet(device.streamOverrides?.inputMode) ? 1 : 0),
    gestures: 0,
    pen: countInputOverrides(device.inputOverrides, INPUT_SECTION_KEYS.pen),
    sync: device.syncMode === "separate" ? 1 : 0,
  };
}

/** One section: a card with its title, how many settings are overridden, and a reset for all of them. */
function Section({
  id,
  title,
  subtitle,
  count,
  onResetAll,
  busy,
  children,
}: {
  id: SectionId;
  title: string;
  subtitle?: string;
  count: number;
  onResetAll?: () => void;
  busy?: boolean;
  children: React.ReactNode;
}) {
  return (
    <section className="card settings-card" id={id} data-section={id} aria-labelledby={`${id}-title`}>
      <div className="card-header">
        <div>
          <h2 id={`${id}-title`}>{title}</h2>
          {subtitle && <p>{subtitle}</p>}
        </div>
        <div className="actions">
          {count > 0 && <span className="srow-mark over">{count} overridden</span>}
          {onResetAll && (
            <DisabledReason reason={null}>
              <button
                className="button small quiet"
                type="button"
                disabled={busy || count === 0}
                title={count === 0 ? "Nothing in this section is overridden." : "Every setting in this section follows the default again."}
                onClick={onResetAll}
              >
                Reset all overrides
              </button>
            </DisabledReason>
          )}
        </div>
      </div>
      {children}
    </section>
  );
}

function DeviceSettingsView({ device }: { device: DeviceView }) {
  const host = useHost();
  const router = useRouter();
  const toast = useToast();
  const { status, inputStatus } = host;
  const actions = useDeviceActions(device);
  const { busy, run } = actions;
  const usb = useUsbDevices();
  const usbModes = host.available?.usb.modes ?? fallbackUsbModes;
  const hostDefaultMode = host.available?.usb.settings.defaultMode ?? "auto";

  const connected = device.state === "connected";
  const trying = device.state === "connecting" || device.state === "waiting";
  const streamingHere = connected && device.active.display;
  const state = STATE[device.state] ?? STATE.offline;
  const reason = reasonOf(device);
  const canDial = routeOf(device) !== null;
  const cable = device.usb ?? null;
  const syncSupported = device.capabilities.profileSync;
  const counts = sectionCounts(device);
  const total = Object.values(counts).reduce((sum, count) => sum + count, 0);

  // ---- Name ----
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(device.name);
  const handleRename = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!name.trim()) {
      toast("Device name is required.", "error");
      return;
    }
    if (name.trim() === device.name) {
      setRenaming(false);
      return;
    }
    if (await run("rename", "rename_device", { name: name.trim() }, "Device renamed.", "Unable to rename the device.")) {
      setRenaming(false);
    }
  };

  // ---- Endpoint ----
  const [endpoint, setEndpoint] = useState<ConnectParams>(() => toParams(device));
  const [endpointDirty, setEndpointDirty] = useState(false);
  // Follow the saved endpoint until the user starts editing it.
  useEffect(() => {
    if (!endpointDirty) {
      setEndpoint(toParams(device));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [device.transport, device.address, device.port, device.adbSerial, endpointDirty]);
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

  // ---- Saving ----
  const saveStream = (next: StreamOverrides, done: string) =>
    void run("stream-settings", "set_device_stream_overrides", { overrides: next }, done, "Unable to save the stream settings.");
  const saveInput = (overrides: InputOverrides) =>
    void run("permissions", "set_device_input_overrides", { overrides }, null, "Unable to save this device's input settings.");
  const saveDisplay = (displayId: string | null, mode: DeviceView["displayMode"], done: string) =>
    void run("display", "set_device_display", { displayId, mode: mode ?? null }, done, "Unable to save the display for this device.");
  const inputSettings = device.inputSettings ?? fallbackInputSettings;
  const inputDefaults = inputStatus?.settings ?? fallbackInputSettings;
  const effective = inputNames(device.effectivePermissions);
  const streamBusy = busy === "stream-settings";
  const inputBusy = busy === "permissions";

  const resetAll = async () => {
    // One command per store; each answers with the fresh list. A failure stops the rest and
    // says which part was not reset.
    const steps: Array<[string, string, Record<string, unknown>, string]> = [];
    if (Object.values((device.streamOverrides ?? {}) as StreamOverrides).some(isSet)) steps.push(["stream-settings", "set_device_stream_overrides", { overrides: {} }, "the stream settings"]);
    if (counts.input + counts.pen > 0) steps.push(["permissions", "set_device_input_overrides", { overrides: {} }, "the input and pen settings"]);
    if (device.targetDisplayId || device.displayMode) steps.push(["display", "set_device_display", { displayId: null, mode: null }, "the display"]);
    if (counts.connection > 0) steps.push(["route", "set_device_usb_options", { usbMode: "default", preferredRoute: "auto" }, "the connection settings"]);
    if (counts.sync > 0) steps.push(["sync", "set_device_sync_mode", { mode: "shared" }, "the sync mode"]);
    const done: string[] = [];
    for (const [action, command, args, what] of steps) {
      const already = done.length > 0 ? `; ${done.join(", ")} ${done.length === 1 ? "was" : "were"} reset before it` : "";
      const ok = await run(action, command, args, null, `Unable to reset ${what}${already}, and the settings after it were left as they are.`);
      if (!ok) {
        return;
      }
      done.push(what);
    }
    toast(`${device.name} follows the defaults for every setting.`, "success");
  };

  // ---- Pairing ----
  const [pairedIds, setPairedIds] = useState<string[]>([]);
  const [confirmUnpair, setConfirmUnpair] = useState(false);
  useEffect(() => {
    invoke<string[]>("paired_device_ids")
      .then((ids) => setPairedIds(ids ?? []))
      .catch(() => setPairedIds([]));
  }, [device.deviceUid]);
  const paired = Boolean(device.deviceUid) && pairedIds.some((id) => id.toLowerCase() === (device.deviceUid ?? "").toLowerCase());

  // ---- Forget ----
  const [confirmForget, setConfirmForget] = useState(false);
  const forget = async () => {
    if (await run("forget", "forget_device", {}, `Forgot ${device.name}.`, "Unable to forget the device.")) {
      router.push("/");
    }
  };

  // ---- Filter ----
  const [query, setQuery] = useState("");
  const [onlyOverridden, setOnlyOverridden] = useState(false);
  const filter = useMemo(() => ({ query: query.trim().toLowerCase(), onlyOverridden }), [query, onlyOverridden]);
  const filtering = filter.query !== "" || filter.onlyOverridden;

  // ---- Section list: which section is in view, and going to one ----
  const [current, setCurrent] = useState<SectionId>("device");
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const root = content.current?.closest(".view-scroll") ?? null;
    const sections = Array.from(content.current?.querySelectorAll<HTMLElement>("[data-section]") ?? []);
    if (sections.length === 0 || typeof IntersectionObserver === "undefined") {
      return;
    }
    const visible = new Set<string>();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const id = (entry.target as HTMLElement).dataset.section ?? "";
          if (entry.isIntersecting) {
            visible.add(id);
          } else {
            visible.delete(id);
          }
        }
        // The first section, in page order, that crosses the band near the top of the view.
        const first = SECTIONS.find((section) => visible.has(section.id));
        if (first) {
          setCurrent(first.id);
        }
      },
      { root, rootMargin: "-12% 0px -70% 0px", threshold: 0 }
    );
    sections.forEach((section) => observer.observe(section));
    return () => observer.disconnect();
  }, [device.id]);

  const goTo = useCallback((id: string, smooth = true) => {
    const target = document.getElementById(id);
    if (!target) {
      return;
    }
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    target.scrollIntoView({ behavior: smooth && !reduce ? "smooth" : "auto", block: "start" });
    try {
      window.history.replaceState(window.history.state, "", `${window.location.pathname}${window.location.search}#${id}`);
    } catch (_error) {
      // The address simply does not follow the section then.
    }
  }, []);
  // A link to a section opens at that section.
  useEffect(() => {
    const wanted = window.location.hash.replace(/^#/, "");
    if (SECTIONS.some((section) => section.id === wanted)) {
      // After the view has been laid out (the shell scrolls a new view to its top first).
      const timer = setTimeout(() => goTo(wanted, false), 60);
      return () => clearTimeout(timer);
    }
  }, [device.id, goTo]);

  return (
    <>
      <nav className="breadcrumb" aria-label="Breadcrumb">
        <Link href="/">Devices</Link>
        <span aria-hidden="true">/</span>
        <span aria-current="page">{device.name}</span>
      </nav>

      <header className="device-header">
        <div className="device-header-main">
          <Link className="button small quiet" href="/" aria-label="Back to Devices">
            ← Devices
          </Link>
          {renaming ? (
            <form className="rename" onSubmit={handleRename}>
              <input
                className="input"
                aria-label={`New name for ${device.name}`}
                value={name}
                maxLength={48}
                onChange={(event) => setName(event.target.value)}
                autoFocus
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    setRenaming(false);
                    setName(device.name);
                  }
                }}
              />
              <button className="button small" type="submit" disabled={busy !== null}>
                {busy === "rename" ? "Saving" : "Save"}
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
            <div className="device-title">
              <h1 id="page-title" tabIndex={-1}>
                {device.name}
              </h1>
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
            </div>
          )}
          <div className="device-header-facts">
            <span>{device.model ?? "Model not reported"}</span>
            <span key={state.label} className="status changes">
              {state.tone === "busy" ? <Hourglass size={16} /> : <span className={`dot ${state.tone}`} aria-hidden="true" />}
              <span>{state.label}</span>
            </span>
            {device.routes?.usb && <span className={`tag${connected && routeOf(device) === "usb" ? " on" : ""}`}>USB</span>}
            {device.routes?.wifi && <span className={`tag${connected && routeOf(device) === "wifi" ? " on" : ""}`}>Wi-Fi</span>}
            {streamingHere && <span className="tag on">Streaming here</span>}
            {device.isActive && !streamingHere && <span className="tag">Active device</span>}
            {host.stale.has("devices") && <StaleMark />}
          </div>
          {reason && <p className={`note${device.state === "error" ? " error" : ""}`}>{reason}</p>}
          {!connected && !reason && cable?.message && <p className="note">{cable.message}</p>}
          {!connected && cable && <OpenAppButton usb={cable} />}
          {device.namePendingPush && <p className="note">The new name has not reached the device yet.</p>}
          {connected && device.reportsIdentity && !device.capabilities.setName && (
            <p className="note">Names set here stay on this PC. Update the device app to rename the device from here.</p>
          )}
          {!connected && (
            <p className="note">
              This device is not connected. Its settings can be changed now and apply when it connects; what it reported
              last time is shown.
            </p>
          )}
        </div>
        <div className="page-actions">
          {connected && !streamingHere && (
            <button className="button primary" type="button" disabled={busy !== null} onClick={actions.streamHere}>
              {busy === "stream" && <Hourglass size={16} gold={false} />} {busy === "stream" ? "Starting" : "Start stream"}
            </button>
          )}
          {streamingHere && (
            <button className="button" type="button" disabled={busy !== null} onClick={actions.stopStream}>
              Stop stream
            </button>
          )}
          {!connected && (
            <DisabledReason reason="Connect the device to start a stream.">
              <button className="button" type="button" disabled>
                Start stream
              </button>
            </DisabledReason>
          )}
          {connected || trying ? (
            <button className="button" type="button" disabled={busy !== null} onClick={actions.disconnect}>
              {trying ? "Stop trying" : "Disconnect"}
            </button>
          ) : (
            <DisabledReason reason={canDial ? null : "No address or USB connection is saved."}>
              <button className="button primary" type="button" disabled={busy !== null || !canDial} onClick={actions.connect}>
                {busy === "connect" && <Hourglass size={16} gold={false} />} {busy === "connect" ? "Connecting" : "Connect"}
              </button>
            </DisabledReason>
          )}
          {connected && !device.isActive && (
            <button
              className="button"
              type="button"
              disabled={busy !== null}
              onClick={() => run("active", "set_active_device", {}, `${device.name} is now the active device.`, "Unable to make this the active device.")}
            >
              Make active
            </button>
          )}
        </div>
      </header>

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

      <div className="settings-toolbar" role="search">
        <input
          className="input"
          type="search"
          placeholder="Search this device's settings"
          aria-label="Search this device's settings"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape" && query) {
              event.stopPropagation();
              setQuery("");
            }
          }}
        />
        <Check label="Show only overridden" checked={onlyOverridden} onChange={setOnlyOverridden} />
        <span className="settings-toolbar-count">{total === 0 ? "Every setting follows the default" : `${total} overridden`}</span>
        <button
          className="button small quiet"
          type="button"
          disabled={busy !== null || total === 0}
          title={total === 0 ? "Nothing is overridden for this device." : "Every setting of this device follows the default again."}
          onClick={resetAll}
        >
          Reset all overrides
        </button>
      </div>

      <div className="settings-layout">
        <nav className="section-nav" aria-label="Sections">
          <ul>
            {SECTIONS.map((section) => (
              <li key={section.id}>
                <a
                  href={`#${section.id}`}
                  aria-current={current === section.id ? "location" : undefined}
                  onClick={(event) => {
                    event.preventDefault();
                    setCurrent(section.id);
                    goTo(section.id);
                  }}
                >
                  <span>{section.label}</span>
                  {counts[section.id] > 0 && (
                    <span className="tab-count" title={`${counts[section.id]} overridden`}>
                      {counts[section.id]}
                      <span className="sr-only"> overridden</span>
                    </span>
                  )}
                </a>
              </li>
            ))}
          </ul>
        </nav>

        <SettingsFilter.Provider value={filter}>
          <div className={`settings-sections${filtering ? " filtering" : ""}`} ref={content}>
            <Section id="device" title="Device" subtitle="What this device is and what it reported" count={0}>
              <SettingNote>
                <DeviceSpecificsNote device={device} stateLabel={state.label} />
              </SettingNote>
              <SettingRows>
                <SettingRow
                  label="Pairing"
                  help={
                    paired
                      ? "Paired with this PC: it connects with its own key. Removing the pairing deletes that key; the device and its settings stay, and it must be paired again (QR code or approval on the device)."
                      : device.deviceUid
                        ? "Not paired with a key. Pair it from the Devices view with Pair a device."
                        : "Whether it is paired is known once it has connected with an up-to-date app."
                  }
                  keywords="pair key qr unpair trust"
                >
                  {confirmUnpair ? (
                    <>
                      <button
                        className="button small danger"
                        type="button"
                        disabled={busy !== null}
                        onClick={async () => {
                          if (await run("unpair", "remove_device_pairing", {}, `The pairing of ${device.name} was removed.`, "Unable to remove the pairing.")) {
                            setConfirmUnpair(false);
                            setPairedIds((ids) => ids.filter((id) => id.toLowerCase() !== (device.deviceUid ?? "").toLowerCase()));
                          }
                        }}
                      >
                        {busy === "unpair" ? "Removing" : "Remove the pairing"}
                      </button>
                      <button className="button small quiet" type="button" onClick={() => setConfirmUnpair(false)}>
                        Keep it
                      </button>
                    </>
                  ) : (
                    <DisabledReason reason={paired ? null : "There is no pairing to remove."}>
                      <button className="button small quiet danger" type="button" disabled={busy !== null || !paired} onClick={() => setConfirmUnpair(true)}>
                        Remove pairing
                      </button>
                    </DisabledReason>
                  )}
                </SettingRow>
                <SettingRow
                  label="Forget this device"
                  help="Disconnects it and removes it, its settings and its pairing from this PC."
                  keywords="remove delete"
                >
                  {confirmForget ? (
                    <>
                      <button className="button small danger" type="button" disabled={busy !== null} onClick={forget}>
                        {busy === "forget" ? "Forgetting" : "Forget it"}
                      </button>
                      <button className="button small quiet" type="button" onClick={() => setConfirmForget(false)}>
                        Keep it
                      </button>
                    </>
                  ) : (
                    <button className="button small quiet danger" type="button" disabled={busy !== null} onClick={() => setConfirmForget(true)}>
                      Forget
                    </button>
                  )}
                </SettingRow>
              </SettingRows>
            </Section>

            <Section
              id="connection"
              title="Connection"
              subtitle={endpointOf(device)}
              count={counts.connection}
              busy={busy !== null}
              onResetAll={() =>
                run("route", "set_device_usb_options", { usbMode: "default", preferredRoute: "auto" }, "The connection settings follow the defaults.", "Unable to reset the connection settings.")
              }
            >
              <SettingRows>
                {connected && device.usbRoute && (
                  <SettingRow
                    label="Route in use"
                    help={
                      device.usbRoute.mode === "tether"
                        ? `Over the USB tethering network${device.usbRoute.interface ? ` (${device.usbRoute.interface})` : ""}, straight to the device's address.`
                        : device.usbRoute.mode === "accessory"
                          ? "Over the cable as a USB accessory, without USB debugging."
                          : "Over the cable through adb (USB debugging)."
                    }
                    keywords="usb tethering accessory adb route speed"
                  >
                    <span>
                      {device.usbRoute.label}, {device.usbRoute.address}
                      {device.usbRoute.linkSpeedBps ? `, link ${linkSpeedText(device.usbRoute.linkSpeedBps)}` : ""}
                    </span>
                  </SettingRow>
                )}
                <SettingRow
                  label="Preferred route"
                  help={
                    device.routes?.usb && device.routes?.wifi
                      ? "Known by cable and by address. Automatic uses USB while the cable is attached and Wi-Fi when it is not."
                      : device.routes?.usb
                        ? "Known by cable only. Save an address below to add a Wi-Fi route."
                        : "Known by address only. Plug the device in and connect once to add a USB route."
                  }
                  overridden={(device.preferredRoute ?? "auto") !== "auto"}
                  defaultText="Automatic"
                  onReset={() => run("route", "set_device_usb_options", { preferredRoute: "auto" }, "The route is chosen automatically.", "Unable to set the preferred route.")}
                  busy={busy !== null}
                  keywords="usb wifi wi-fi network cable"
                >
                  <Select
                    value={(device.preferredRoute ?? "auto") as string}
                    disabled={busy !== null}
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
                </SettingRow>

                <SettingRow
                  label="USB mode"
                  help={
                    device.usbModeAvailable === false
                      ? `${USB_MODE_SHORT[device.usbModeResolved ?? "accessory"]} is not available now. ${device.usbModeNote ?? ""}`
                      : device.usbMode === "auto" || !device.usbMode
                        ? `${usbModeText("auto", device.usbModeResolved)}. The best mode that is available is chosen when the device connects.`
                        : device.usbModeNote ?? usbModes.find((mode) => mode.mode === device.usbMode)?.note
                  }
                  overridden={device.usbModeSetting != null}
                  defaultText={hostDefaultMode === "auto" ? "Automatic" : USB_MODE_SHORT[hostDefaultMode]}
                  onReset={() => run("usbmode", "set_device_usb_options", { usbMode: "default" }, "The USB mode follows the host default.", "Unable to set the USB mode.")}
                  busy={busy !== null}
                  keywords="adb accessory tethering debugging cable"
                >
                  <Select
                    value={(device.usbModeSetting ?? "") as string}
                    disabled={busy !== null}
                    onChange={(next) => run("usbmode", "set_device_usb_options", { usbMode: next || "default" }, "USB mode saved.", "Unable to set the USB mode.")}
                    options={[
                      {
                        value: "",
                        label: `Host default (${hostDefaultMode === "auto" ? usbModeText("auto", device.usbModeResolved) : USB_MODE_SHORT[hostDefaultMode]})`,
                      },
                      { value: "auto", label: device.usbModeSetting === "auto" ? usbModeText("auto", device.usbModeResolved) : "Automatic" },
                      ...usbModeOptions(usbModes),
                    ]}
                  />
                </SettingRow>

                <SettingRow
                  label="Connect automatically"
                  help="Connects when the host starts or the device is plugged in, and reconnects when the link drops."
                  keywords="auto reconnect"
                >
                  <Toggle
                    label="Connect automatically"
                    checked={device.autoConnect}
                    disabled={busy !== null}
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
                </SettingRow>

                <SettingRow
                  label="Address and port"
                  help={cable ? `On USB now: ${usbStateOf(cable).label.toLowerCase()}.` : "How this device is dialed."}
                  keywords="ip host serial endpoint"
                  below={
                    <form className="stack" onSubmit={handleEndpointSave}>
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
                        <DisabledReason reason={endpointDirty ? null : "Nothing was changed."}>
                          <button className="button small" type="submit" disabled={!endpointDirty || busy !== null}>
                            {busy === "endpoint" ? "Saving" : "Save connection"}
                          </button>
                        </DisabledReason>
                        {endpointDirty && (
                          <button className="button small quiet" type="button" onClick={() => setEndpointDirty(false)}>
                            Discard changes
                          </button>
                        )}
                        {endpoint.transport === "usb" && (
                          <button className="button small quiet" type="button" disabled={usb.usbLoading} onClick={usb.refreshUsbDevices}>
                            Refresh USB devices
                          </button>
                        )}
                      </div>
                    </form>
                  }
                >
                  <span className="srow-value">{routesText(device)}</span>
                </SettingRow>
              </SettingRows>
              {device.usbForward && (
                <SettingNote>
                  Forwarded now: 127.0.0.1:{device.usbForward.localPort} to {device.usbForward.serial} port {device.usbForward.devicePort}.
                </SettingNote>
              )}
            </Section>

            <Section
              id="display"
              title="Display and virtual display"
              subtitle="Which display this device shows and the mode saved for it"
              count={counts.display}
              busy={busy !== null}
              onResetAll={() => saveDisplay(device.targetDisplayId ?? null, null, "The mode follows what the device reports.")}
            >
              <SettingRows>
                <DisplayModeRow device={device} busy={busy !== null} save={saveDisplay} />
              </SettingRows>
              <SettingNote>
                This build does not change the mode of a Windows or virtual display from here, and the virtual display driver
                is asked for a number of displays, not for one display per device: create the displays under{" "}
                <Link href="/driver">Driver</Link>, then choose one for each device here.
              </SettingNote>
              {device.displayCaps ? (
                <SettingNote>
                  <DisplayCapsDetails caps={device.displayCaps} />
                </SettingNote>
              ) : (
                <SettingNote>
                  This device has not reported its display modes and decoder limits. App versions that support it send them
                  when the device connects.
                </SettingNote>
              )}
            </Section>

            <Section
              id="stream"
              title="Stream"
              subtitle="The picture sent to this device"
              count={counts.stream}
              busy={busy !== null}
              onResetAll={async () => {
                if (device.targetDisplayId && !(await run("display", "set_device_display", { displayId: null, mode: device.displayMode ?? null }, null, "Unable to reset the screen for this device."))) {
                  return;
                }
                // The input mode is reset with Remote input, not here.
                saveStream({ inputMode: device.streamOverrides?.inputMode ?? null }, "The stream settings follow the defaults.");
              }}
            >
              <SettingRows>
                <SettingRow
                  label="Screen to stream"
                  help="The display that is captured for this device, and the one its touch and pen land on."
                  overridden={device.targetDisplayId != null}
                  defaultText="the session's display"
                  onReset={() => saveDisplay(null, device.displayMode ?? null, "This device follows the session's display.")}
                  busy={busy !== null}
                  keywords="display monitor screen picker preview test pattern identify"
                  below={
                    <>
                      <ScreenPicker
                        device={device}
                        busy={busy !== null}
                        onPick={(displayId, done) => saveDisplay(displayId, device.displayMode ?? null, done)}
                      />
                      {(device.displayConflicts ?? []).length > 0 && (
                        <p className="note error">
                          Also set for {(device.displayConflicts ?? []).join(", ")}. Devices set to the same display show the same picture,
                          and their touch and pen land on the same display.
                        </p>
                      )}
                    </>
                  }
                >
                  <span className="srow-value">
                    {device.targetDisplayId == null
                      ? "The session's display"
                      : device.targetDisplayId === TEST_PATTERN_ID
                        ? "Test pattern"
                        : device.targetDisplayId.replace(/^\\\\\.\\/, "")}
                  </span>
                </SettingRow>
                <StreamCodecSettings device={device} defaults={status.settings} busy={streamBusy} save={saveStream} />
                <EncoderSetting device={device} busy={streamBusy} save={saveStream} />
                <FrameRateSetting device={device} defaultHz={status.settings.refreshCapHz} busy={streamBusy} save={saveStream} />
                <StreamSizeSetting device={device} busy={streamBusy} save={saveStream} />
                <ScalingSetting device={device} busy={streamBusy} save={saveStream} />
              </SettingRows>
              <StreamSummary device={device} />
            </Section>

            <Section
              id="input"
              title="Remote input"
              subtitle="Keyboard, touch and mouse from this device"
              count={counts.input}
              busy={busy !== null}
              onResetAll={async () => {
                if (
                  isSet(device.streamOverrides?.inputMode) &&
                  !(await run("stream-settings", "set_device_stream_overrides", { overrides: { ...(device.streamOverrides ?? {}), inputMode: null } }, null, "Unable to reset the input mode; the other input settings were left as they are."))
                ) {
                  return;
                }
                if (countInputOverrides(device.inputOverrides, INPUT_SECTION_KEYS.input) > 0) {
                  await run("permissions", "set_device_input_overrides", { overrides: withoutInputOverrides(device.inputOverrides, INPUT_SECTION_KEYS.input) }, "The remote input settings follow the defaults.", "Unable to reset the remote input settings; the input mode was reset.");
                }
              }}
            >
              <SettingRows>
                <SettingRow
                  label="Input mode"
                  help="The kinds of input this device is used for."
                  overridden={isSet(device.streamOverrides?.inputMode)}
                  defaultText={status.settings.inputMode}
                  onReset={() => saveStream({ ...(device.streamOverrides ?? {}), inputMode: null }, "The input mode follows the host setting.")}
                  busy={streamBusy}
                  keywords="touch pen keyboard mouse touchpad macros kinds"
                >
                  <InputModeSelect
                    aria-label="Input mode"
                    value={device.streamOverrides?.inputMode ?? status.settings.inputMode}
                    disabled={streamBusy}
                    onChange={(inputMode) => saveStream({ ...(device.streamOverrides ?? {}), inputMode }, "Input mode saved.")}
                  />
                </SettingRow>
              </SettingRows>
              <InputSettingsEditor
                part="input"
                values={inputSettings}
                defaults={inputDefaults}
                overrides={device.inputOverrides ?? {}}
                busy={inputBusy}
                onChange={saveInput}
              />
              <SettingNote>
                Injected from this device now: {effective.length > 0 ? effective.join(", ") : "nothing"}. Remote input stays off
                until it is turned on, here or for all devices on the <Link href="/input">Input</Link> view.
              </SettingNote>
            </Section>

            <Section id="gestures" title="Touch gestures" subtitle="Recognised on the device" count={0}>
              <SettingNote>
                The device recognises gestures itself; its gesture settings are part of its settings profile. They are set in the
                device app under Settings, Input.
              </SettingNote>
              <SettingRows>{null}</SettingRows>
            </Section>

            <Section
              id="pen"
              title="Pen"
              subtitle="Pressure, tilt, buttons and palm rejection"
              count={counts.pen}
              busy={busy !== null}
              onResetAll={() => saveInput(withoutInputOverrides(device.inputOverrides, INPUT_SECTION_KEYS.pen))}
            >
              <InputSettingsEditor
                part="pen"
                values={inputSettings}
                defaults={inputDefaults}
                overrides={device.inputOverrides ?? {}}
                busy={inputBusy}
                onChange={saveInput}
              />
              {connected && <SettingNote>The pen of this device is {device.penInRange ? "in range" : "not in range"}.</SettingNote>}
            </Section>

            <Section
              id="sync"
              title="Sync"
              subtitle="This device's settings profile"
              count={counts.sync}
              busy={busy !== null}
              onResetAll={() => run("sync", "set_device_sync_mode", { mode: "shared" }, "This device shares its settings with the other devices.", "Unable to change how this device's settings are synced.")}
            >
              <SettingRows>
                <SettingRow
                  label="Sync settings with this device"
                  help={
                    !device.reportsIdentity
                      ? "Whether this device can sync is known once it connects with an up-to-date app."
                      : !syncSupported
                        ? "Update the device app to sync profiles from here."
                        : `${PROFILE_STATUS[device.profile.status] ?? device.profile.status}${device.profile.error ? `: ${device.profile.error}` : ""}.`
                  }
                  keywords="profile"
                >
                  <Toggle
                    label="Sync settings with this device"
                    checked={device.syncEnabled}
                    disabled={!syncSupported || busy !== null}
                    title={!syncSupported ? "This device's app does not support profile sync." : undefined}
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
                  <DisabledReason
                    reason={
                      !syncSupported
                        ? "This device's app does not support profile sync."
                        : !connected
                          ? "Connect the device to sync."
                          : !device.syncEnabled
                            ? "Turn sync on first."
                            : null
                    }
                  >
                    <button
                      className="button small"
                      type="button"
                      disabled={!syncSupported || !connected || !device.syncEnabled || busy !== null}
                      onClick={() => run("sync", "sync_profile_now", {}, "Profile sync started.", "Unable to sync the profile.")}
                    >
                      Sync now
                    </button>
                  </DisabledReason>
                </SettingRow>
                <SyncModeSetting
                  device={device}
                  busy={busy !== null}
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
              </SettingRows>
            </Section>
          </div>
        </SettingsFilter.Provider>
      </div>
    </>
  );
}

function DeviceSpecificsNote({ device, stateLabel }: { device: DeviceView; stateLabel: string }) {
  return <DeviceSpecifics device={device} stateLabel={stateLabel} />;
}

function DevicePageInner() {
  const host = useHost();
  const params = useSearchParams();
  const id = params?.get("id") ?? "";
  const { devices, availableDevices, backend, refreshDevices } = host;
  const [read, setRead] = useState<"loading" | "done" | "failed">(devices.length > 0 ? "done" : "loading");
  const readList = useCallback(async () => {
    setRead((current) => (current === "done" ? current : "loading"));
    const list = await refreshDevices();
    setRead((current) => (list ? "done" : current === "done" ? current : "failed"));
  }, [refreshDevices]);
  useEffect(() => {
    void readList();
  }, [readList]);
  useEffect(() => {
    if (read === "failed" && backend === "online" && !host.stale.has("devices")) {
      setRead("done");
    }
  }, [read, backend, host.stale]);

  const device = devices.find((candidate) => candidate.id === id) ?? null;
  // The last known name, so a device that is removed while its page is open can be named.
  const lastName = useRef<string | null>(null);
  if (device) {
    lastName.current = device.name;
  }

  if (device) {
    return <DeviceSettingsView key={device.id} device={device} />;
  }

  const detected = availableDevices.find((candidate) => candidate.id === id);
  return (
    <>
      <nav className="breadcrumb" aria-label="Breadcrumb">
        <Link href="/">Devices</Link>
        <span aria-hidden="true">/</span>
        <span aria-current="page">{lastName.current ?? "Device"}</span>
      </nav>
      <section className="card">
        <h1 id="page-title" tabIndex={-1} className="sr-only">
          Device
        </h1>
        {read === "loading" && <Loading>Reading the device list</Loading>}
        {read === "failed" && (
          <InlineError what="The device list could not be read." error={host.backendError ?? "The host did not answer."} onRetry={() => void readList()} />
        )}
        {read === "done" && (
          <EmptyState
            title={
              !id
                ? "No device was chosen"
                : detected
                  ? `${detected.name} is not added yet`
                  : lastName.current
                    ? `${lastName.current} was removed`
                    : "This device is not saved on this PC"
            }
            actions={
              <Link className="button primary" href="/">
                Back to Devices
              </Link>
            }
          >
            {!id
              ? "Open a device's settings from its card on the Devices view."
              : detected
                ? "It is detected but not saved. Add it from the Available devices tab; its settings page is there once it is saved."
                : "It may have been forgotten, or the link is to a device of another PC. Saved devices are listed on the Devices view."}
          </EmptyState>
        )}
      </section>
    </>
  );
}

export default function DevicePage() {
  return (
    // `useSearchParams` needs a boundary in a statically exported page.
    <Suspense fallback={<Loading>Opening the device</Loading>}>
      <DevicePageInner />
    </Suspense>
  );
}
