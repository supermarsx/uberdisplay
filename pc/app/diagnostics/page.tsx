"use client";

// Diagnostics: what the host knows about itself and each device, the event log, a report
// that can be copied or saved, and two self-tests. Nothing on this view injects input or
// changes a connection.

import { useCallback, useEffect, useRef, useState } from "react";
import { codecLabel, hdrNames } from "../components/DeviceSettings";
import { useLoadable } from "../components/Failure";
import { Notice } from "../components/Notice";
import { useToast } from "../components/Toast";
import { NetworkDiagnosticsCard } from "../components/NetworkDevices";
import { Hourglass, Card, Check, EmptyState, Metric, Metrics, PageHeader, Select, Status, type Tone } from "../components/ui";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import type { DeviceView, ElevationStatus, KindCounters, PointerMappingView, SessionStats } from "../lib/types";

type HostDiagnostics = {
  appVersion: string;
  build: string;
  protocolVersion: number;
  os: string;
  adbState: string;
  adbMessage?: string | null;
  adbPath?: string | null;
  adbVersion?: string | null;
  usbWatching: string;
  usbAttached: number;
  driverInstalled: boolean;
  driverActive: boolean;
  encoder?: string | null;
  encoderHardware?: boolean | null;
  encoderNote?: string | null;
  captureSource?: string | null;
  captureScale?: string | null;
  stream?: { width: number; height: number; fps: number; bitrateKbps: number } | null;
  streamStats: SessionStats;
  keyframeRequests: number;
  events: number;
};

type LogEvent = {
  seq: number;
  timestampMs: number;
  severity: "info" | "warning" | "error";
  deviceId?: string | null;
  code: string;
  message: string;
};

type SelfTest = { passed: boolean; summary: string; output: string; durationMs: number };

const SEVERITY_TONE: Record<LogEvent["severity"], Tone> = { info: "idle", warning: "warn", error: "danger" };
const SEVERITY_LABEL: Record<LogEvent["severity"], string> = { info: "Info", warning: "Warning", error: "Error" };

const STATE_LABEL: Record<string, string> = {
  connected: "Connected",
  connecting: "Connecting",
  waiting: "Waiting for device",
  offline: "Not connected",
  error: "Error",
};

const USB_WATCHING: Record<string, string> = {
  "polling+notifications": "On: plug-in notifications and a check every 2 seconds",
  polling: "On: a check every 2 seconds",
  off: "Off",
};

const time = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour12: false }) + "." + String(ms % 1000).padStart(3, "0");

const countersText = (counters?: KindCounters): string => {
  if (!counters || counters.received === 0) {
    return "None received";
  }
  const ignored = [
    counters.ignoredNotAllowed ? `${counters.ignoredNotAllowed} not allowed` : null,
    counters.ignoredPalm ? `${counters.ignoredPalm} palm rejection` : null,
    counters.ignoredPenInUse ? `${counters.ignoredPenInUse} another pen in use` : null,
    counters.ignoredDryRun ? `${counters.ignoredDryRun} dry run` : null,
    counters.ignoredOutsidePicture ? `${counters.ignoredOutsidePicture} beside the picture` : null,
  ].filter(Boolean);
  return `${counters.received} received, ${counters.applied} applied${ignored.length ? `, ignored: ${ignored.join(", ")}` : ""}${
    counters.failed ? `, ${counters.failed} failed` : ""
  }`;
};

const MAPPING_SOURCES: Record<string, string> = {
  stream: "the display the running stream captures",
  device: "the display saved for this device",
  session: "the session's display",
  primary: "the primary display; none is chosen",
};

const percent = (value: number) => `${(value * 100).toFixed(1)} %`;

/**
 * Where a device's touch and pen positions land: the display, the rectangle on the desktop,
 * the picture's place on the device's screen and the last few positions it sent. Read every
 * two seconds while shown; a failed read keeps the last values and says so.
 */
function PointerMapping({ device }: { device: DeviceView }) {
  const [mapping, setMapping] = useState<PointerMappingView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const deviceId = device.id;
  useEffect(() => {
    let cancelled = false;
    let busy = false;
    const read = async () => {
      if (busy || document.hidden) {
        return;
      }
      busy = true;
      try {
        const next = await invoke<PointerMappingView>("device_pointer_mapping", { deviceId });
        if (!cancelled) {
          setMapping(next);
          setError(null);
        }
      } catch (err) {
        if (!cancelled) {
          setError(describeError(err, "The pointer mapping could not be read."));
        }
      } finally {
        busy = false;
      }
    };
    read();
    const timer = window.setInterval(read, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [deviceId]);

  if (!mapping) {
    return (
      <div className="pointer-mapping">
        <h3 className="pointer-mapping-title">Pointer mapping</h3>
        <p className={error ? "note error" : "note"}>{error ?? "Reading where touch and pen positions land."}</p>
      </div>
    );
  }
  const picture = mapping.picture;
  const cropped = mapping.crop.width < 0.999 || mapping.crop.height < 0.999;
  return (
    <div className="pointer-mapping">
      <h3 className="pointer-mapping-title">Pointer mapping</h3>
      {error && <p className="note error">Out of date: {error}</p>}
      <Metrics>
        <Metric label="Display touch and pen go to" hint={MAPPING_SOURCES[mapping.displaySource] ?? mapping.displaySource}>
          {mapping.displayId ? `${mapping.displayId}${mapping.displayName ? ` (${mapping.displayName})` : ""}` : "Not known"}
        </Metric>
        <Metric label="Mapping rectangle" hint="Left, top, width and height on the desktop; the primary display's corner is 0, 0.">
          {mapping.left}, {mapping.top}, {mapping.width} × {mapping.height}
        </Metric>
        <Metric label="Desktop corner" hint="The top-left corner of all displays together. Positions are handed to Windows relative to it.">
          {mapping.virtualOriginX}, {mapping.virtualOriginY}
        </Metric>
        <Metric label="Device screen" hint={mapping.frameWidth ? `Picture sent: ${mapping.frameWidth} × ${mapping.frameHeight}` : "No picture is being sent"}>
          {mapping.deviceWidth ? `${mapping.deviceWidth} × ${mapping.deviceHeight}` : "Not reported"}
        </Metric>
        <Metric
          label="Picture on the device"
          hint={
            mapping.pictureRelative
              ? "The device sends positions relative to its picture."
              : mapping.hasBars
                ? "Touches in the bars beside the picture are ignored."
                : "The picture fills the device's screen."
          }
        >
          {mapping.pictureRelative
            ? "Worked out on the device"
            : mapping.deviceWidth && mapping.deviceHeight
            ? `${Math.round(picture.left * mapping.deviceWidth)}, ${Math.round(picture.top * mapping.deviceHeight)}, ${Math.round(
                picture.width * mapping.deviceWidth
              )} × ${Math.round(picture.height * mapping.deviceHeight)}`
            : `${percent(picture.left)}, ${percent(picture.top)}, ${percent(picture.width)} × ${percent(picture.height)}`}
        </Metric>
        {cropped && (
          <Metric label="Part of the display shown">
            {percent(mapping.crop.left)}, {percent(mapping.crop.top)}, {percent(mapping.crop.width)} × {percent(mapping.crop.height)}
          </Metric>
        )}
      </Metrics>
      {mapping.notes.map((note) => (
        <p key={note} className="note">
          {note}
        </p>
      ))}
      {mapping.recent.length === 0 ? (
        <p className="note">No touch or pen positions received from this device since it connected.</p>
      ) : (
        <table className="pointer-points">
          <caption>Last positions received (sent 0 to 32767 across the device's screen) and the desktop pixel each went to</caption>
          <thead>
            <tr>
              <th scope="col">Kind</th>
              <th scope="col">Sent</th>
              <th scope="col">Desktop pixel</th>
              <th scope="col">Result</th>
            </tr>
          </thead>
          <tbody>
            {mapping.recent.map((point, index) => (
              <tr key={`${point.atMs}-${index}`}>
                <td>{point.kind === "pen" ? "Pen" : "Touch"}</td>
                <td>
                  {point.wireX}, {point.wireY}
                </td>
                <td>{point.x != null && point.y != null ? `${point.x}, ${point.y}` : "None"}</td>
                <td>
                  {point.outcome === "mapped" ? "On the picture" : point.outcome === "clamped" ? "Held at the picture's edge" : "In a bar, ignored"}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

function DeviceDiagnostics({ device }: { device: DeviceView }) {
  const caps = device.displayCaps;
  const stats = device.stats;
  const video = device.video;
  const usb = device.usb;
  const capabilityNames = Object.entries(device.capabilities)
    .filter(([, on]) => on)
    .map(([name]) => name);
  return (
    <Card
      className="span-12"
      title={device.name}
      subtitle={`${device.model ?? "Model not reported"}, app ${device.appVersion ?? "version not reported"}`}
    >
      <div className="status-row">
        <Status tone={device.state === "connected" ? "ok" : device.state === "error" ? "danger" : device.state === "offline" ? "idle" : "warn"}>
          {STATE_LABEL[device.state] ?? device.state}
        </Status>
        {device.stateReasonCode && <Status tone="warn">Reason code: {device.stateReasonCode}</Status>}
      </div>
      {device.stateReason && <p className="note">{device.stateReason}</p>}
      <Metrics>
        <Metric label="Route" hint={`Preferred: ${device.preferredRoute ?? "auto"}`}>
          {device.route === "usb" ? `USB (${device.usbMode === "auto" || !device.usbMode ? `auto, using ${device.usbModeResolved ?? "adb"}` : device.usbMode})` : device.route === "wifi" ? "Wi-Fi or Ethernet" : "None known"}
        </Metric>
        <Metric label="Address">{device.address ? `${device.address}:${device.port}` : `None saved, port ${device.port}`}</Metric>
        <Metric label="USB state" hint={usb?.message ?? undefined}>
          {usb ? `adb: ${usb.adbState}, discovery: ${usb.status}` : "Not attached"}
        </Metric>
        <Metric label="Forwarded port">
          {device.usbForward ? `127.0.0.1:${device.usbForward.localPort} to device port ${device.usbForward.devicePort}` : "None"}
        </Metric>
        <Metric label="Handshake and codec">
          {device.state === "connected"
            ? video
              ? `Completed. ${video.codec ?? "Codec not negotiated"}, ${video.width} × ${video.height}`
              : "Completed. No video session configured"
            : "No link"}
        </Metric>
        <Metric label="Capabilities" hint={device.reportsIdentity ? undefined : "The device has not reported its identity."}>
          {capabilityNames.length > 0 ? capabilityNames.join(", ") : "None reported"}
        </Metric>
        <Metric label="Display now">
          {caps
            ? `${caps.currentWidth} × ${caps.currentHeight} at ${caps.currentHz} Hz`
            : device.screen
              ? `${device.screen.width} × ${device.screen.height}`
              : "Not reported"}
        </Metric>
        <Metric label="Display maximum" hint={caps ? `HDR: ${hdrNames(caps.hdrMask).join(", ") || "none"}; ${caps.modes.length} modes` : undefined}>
          {caps ? `${caps.maxWidth} × ${caps.maxHeight} at ${caps.maxHz} Hz` : "Not reported"}
        </Metric>
        <Metric label="Decoders">
          {caps && caps.codecs.length > 0
            ? caps.codecs
                .map(
                  (codec) =>
                    `${codecLabel(codec.codecId)} ${codec.hardware ? "hardware" : "software"} ${codec.maxWidth} × ${codec.maxHeight}${
                      codec.maxFpsAtMax ? ` at ${codec.maxFpsAtMax} fps` : ""
                    }`
                )
                .join("; ")
            : "Not reported"}
        </Metric>
        <Metric
          label="Frame rate requested"
          hint={
            device.streamEffective?.fpsLimitedByDevice
              ? `${device.streamEffective.requestedFps} Hz asked for, limited by the device`
              : device.streamEffective?.manualMaxFps
                ? "Set manually"
                : device.streamEffective?.deviceMaxHz
                  ? `Device maximum ${device.streamEffective.deviceMaxHz} Hz`
                  : "The device has not reported a maximum"
          }
        >
          {device.streamEffective ? `${device.streamEffective.refreshCapHz} fps` : "Not known"}
        </Metric>
        <Metric label="Frame rate achieved" hint={video?.streaming ? `${video.stats.bitrateKbps} kbps` : undefined}>
          {video?.streaming ? `${video.stats.fps.toFixed(1)} fps` : "Not streaming"}
        </Metric>
        <Metric label="Frames sent and acknowledged" hint={stats ? `Queue depth ${stats.queueDepth}` : undefined}>
          {stats ? `${stats.framesSent ?? 0} sent, ${stats.framesAcked} acknowledged` : "No link"}
        </Metric>
        <Metric label="Frame to acknowledgement" hint="Smoothed. Includes network, decode and display on the device.">
          {stats?.ackLatencyMs != null ? `${stats.ackLatencyMs.toFixed(1)} ms` : "Not measured"}
        </Metric>
        <Metric label="Keyframes" hint={stats ? `${stats.keyframeRequests ?? 0} requested by the device` : undefined}>
          {video?.streaming ? `${video.stats.keyframesSent ?? 0} sent` : "Not streaming"}
        </Metric>
        <Metric label="Encode time" hint={video?.streaming && video.stats.captureMs != null ? `Capture ${video.stats.captureMs.toFixed(1)} ms` : undefined}>
          {video?.streaming && video.stats.encodeMs != null ? `${video.stats.encodeMs.toFixed(1)} ms` : "Not streaming"}
        </Metric>
        <Metric label="Keyboard packets">{countersText(stats?.input?.keyboard)}</Metric>
        <Metric label="Touch packets">{countersText(stats?.input?.touch)}</Metric>
        <Metric label="Pen packets">{countersText(stats?.input?.pen)}</Metric>
        <Metric label="Mouse / touchpad packets">{countersText(stats?.input?.mouse)}</Metric>
        <Metric label="Settings sync" hint={device.profile.error ?? undefined}>
          {device.syncEnabled ? `${device.syncMode === "separate" ? "Separate" : "Shared"}, ${device.profile.status}` : "Off"}
        </Metric>
        <Metric label="Reconnects">{stats ? stats.reconnects : "No link"}</Metric>
        <Metric label="Last seen">{device.state === "connected" ? "Now" : device.lastSeen ?? "Never connected"}</Metric>
      </Metrics>
      {stats?.input?.lastError && <p className="note error">Last input error: {stats.input.lastError}</p>}
      {(device.streamWarnings ?? []).map((warning) => (
        <p key={warning} className="note error">
          {warning}
        </p>
      ))}
      {(device.displayConflicts ?? []).length > 0 && (
        <p className="note error">Set to the same display as {(device.displayConflicts ?? []).join(", ")}.</p>
      )}
      <PointerMapping device={device} />
    </Card>
  );
}

export default function DiagnosticsPage() {
  const { devices, backend } = useHost();
  const toast = useToast();
  const [hostInfo, setHostInfo] = useState<HostDiagnostics | null>(null);
  const elevation = useLoadable<ElevationStatus>("elevation_status");
  const [hostError, setHostError] = useState<string | null>(null);
  const [events, setEvents] = useState<LogEvent[]>([]);
  const [eventsError, setEventsError] = useState<string | null>(null);
  const [deviceFilter, setDeviceFilter] = useState("");
  const [severityFilter, setSeverityFilter] = useState<"all" | "warning" | "error">("all");
  const [redact, setRedact] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [loopback, setLoopback] = useState<SelfTest | null>(null);
  const [usbCheck, setUsbCheck] = useState<string | null>(null);
  const [savedPath, setSavedPath] = useState<string | null>(null);
  const busyRef = useRef(false);

  const refresh = useCallback(async () => {
    try {
      const data = await invoke<HostDiagnostics>("diagnostics_snapshot");
      if (data) {
        setHostInfo(data);
        setHostError(null);
      }
    } catch (err) {
      // The last good values stay on screen, marked as out of date.
      setHostError(describeError(err, "The host did not answer."));
    }
    try {
      const list = await invoke<LogEvent[]>("list_events", { deviceId: null, afterSeq: 0 });
      if (list) {
        setEvents(list);
        setEventsError(null);
      }
    } catch (err) {
      setEventsError(describeError(err, "The event log could not be read."));
    }
  }, []);

  useEffect(() => {
    refresh();
    const timer = window.setInterval(refresh, 2000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  /** Runs one action at a time; a second click while one runs does nothing. */
  const act = async (name: string, action: () => Promise<void>, failed: string) => {
    if (busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(name);
    try {
      await action();
    } catch (err) {
      toast(describeError(err, failed), "error", { error: err, what: failed });
    } finally {
      busyRef.current = false;
      setBusy(null);
    }
  };

  const copyReport = () =>
    act(
      "copy",
      async () => {
        const report = await invoke<string>("diagnostics_report", { redact });
        await navigator.clipboard.writeText(report ?? "");
        toast(redact ? "Report copied, with private data replaced by labels." : "Report copied, including private data.", "success");
      },
      "The report could not be copied."
    );

  const saveReport = () =>
    act(
      "save",
      async () => {
        const now = new Date();
        const two = (value: number) => String(value).padStart(2, "0");
        // Local time for the file name; the host accepts exactly this form.
        const localStamp = `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}_${two(now.getHours())}${two(now.getMinutes())}`;
        const path = await invoke<string>("save_diagnostics_report", { redact, localStamp });
        setSavedPath(path ?? null);
        toast("Report saved.", "success");
      },
      "The report could not be saved."
    );

  const runLoopback = () =>
    act(
      "loopback",
      async () => {
        setLoopback(null);
        setLoopback((await invoke<SelfTest>("run_loopback_check")) ?? null);
        refresh();
      },
      "The loopback stream check could not be run."
    );

  const runUsbCheck = () =>
    act(
      "usb",
      async () => {
        setUsbCheck(null);
        await invoke("refresh_usb_devices");
        // The fresh look arrives a moment later.
        await new Promise((resolve) => window.setTimeout(resolve, 1500));
        const status = await invoke<{
          adb: { state: string; message?: string | null };
          devices: Array<{ status: string }>;
        }>("list_usb_devices");
        if (status) {
          const byStatus = status.devices.reduce<Record<string, number>>((counts, device) => {
            counts[device.status] = (counts[device.status] ?? 0) + 1;
            return counts;
          }, {});
          const parts = Object.entries(byStatus).map(([name, count]) => `${count} ${name}`);
          setUsbCheck(
            `adb: ${status.adb.state}${status.adb.message ? ` (${status.adb.message})` : ""}. ${
              status.devices.length === 0 ? "No USB device attached." : `${status.devices.length} attached: ${parts.join(", ")}.`
            }`
          );
        }
        refresh();
      },
      "The USB check could not be run."
    );

  const saved = devices.filter((device) => !device.discovered);
  const nameOf = (id?: string | null) => (id ? saved.find((device) => device.id === id)?.name ?? id : "Host");
  const shown = events
    .filter((event) => (deviceFilter === "" ? true : deviceFilter === "host" ? !event.deviceId : event.deviceId === deviceFilter))
    .filter((event) =>
      severityFilter === "all" ? true : severityFilter === "error" ? event.severity === "error" : event.severity !== "info"
    )
    .slice(-300)
    .reverse();
  const stats = hostInfo?.streamStats;

  return (
    <>
      <PageHeader
        eyebrow="Diagnostics"
        title="Diagnostics"
        lede="The state of this host and of each device, the event log, a report to copy or save, and self-tests."
      />

      <div className="grid">
        <Card className="span-12" title="Host" subtitle="This PC and this build" busy={backend === "loading" && !hostInfo}>
          {hostError && (
            <p className="note error">
              {hostInfo ? "These values are out of date: " : ""}
              {hostError}{" "}
              <button className="button small quiet" type="button" onClick={refresh}>
                Retry
              </button>
            </p>
          )}
          {hostInfo ? (
            <Metrics>
              <Metric label="App version" hint={`Protocol ${hostInfo.protocolVersion}`}>
                {hostInfo.appVersion} ({hostInfo.build} build)
              </Metric>
              <Metric label="Operating system">{hostInfo.os}</Metric>
              <Metric label="adb" hint={hostInfo.adbMessage ?? hostInfo.adbVersion ?? undefined}>
                {hostInfo.adbState}
                {hostInfo.adbPath ? `, ${hostInfo.adbPath}` : ", not found"}
              </Metric>
              <Metric label="USB detection" hint={`${hostInfo.usbAttached} attached`}>
                {USB_WATCHING[hostInfo.usbWatching] ?? hostInfo.usbWatching}
              </Metric>
              <Metric label="Administrator rights" hint={elevation.value?.explanation}>
                {elevation.value
                  ? `${elevation.value.elevated ? "Yes" : elevation.value.canElevate ? "No, asked for when needed" : "No, an administrator's password is needed"}; User Account Control ${
                      elevation.value.uacEnabled == null ? "not known" : elevation.value.uacEnabled ? "on" : "off"
                    }`
                  : elevation.error
                    ? "Could not be read"
                    : "Reading"}
              </Metric>
              <Metric label="Virtual display driver">
                {hostInfo.driverInstalled ? (hostInfo.driverActive ? "Installed, active" : "Installed, not active") : "Not installed"}
              </Metric>
              <Metric label="Encoder" hint={hostInfo.encoderNote ?? "Chosen when a stream starts."}>
                {hostInfo.encoder ? `${hostInfo.encoder} (${hostInfo.encoderHardware ? "hardware" : "software"})` : "No stream started in this run"}
              </Metric>
              <Metric label="Capture source" hint={hostInfo.captureScale ?? undefined}>
                {hostInfo.captureSource ?? "No stream started in this run"}
              </Metric>
              <Metric label="Stream" hint={stats ? `${stats.bitrateKbps} kbps, queue depth ${stats.queueDepth}` : undefined}>
                {stats && stats.fps > 0 ? `${stats.fps.toFixed(1)} fps` : "Not streaming"}
              </Metric>
              <Metric label="Frames" hint={stats ? `${stats.keyframesSent ?? 0} keyframes, ${hostInfo.keyframeRequests} requested` : undefined}>
                {stats ? `${stats.framesSent} sent, ${stats.framesAcked} acknowledged` : "None"}
              </Metric>
              <Metric label="Capture and encode time">
                {stats && stats.captureMs != null && stats.encodeMs != null
                  ? `${stats.captureMs.toFixed(1)} ms, ${stats.encodeMs.toFixed(1)} ms`
                  : "Not measured"}
              </Metric>
            </Metrics>
          ) : (
            !hostError && <p className="note">Reading the host state.</p>
          )}
        </Card>
        <NetworkDiagnosticsCard />

        {saved.length === 0 ? (
          <Card className="span-12" title="Devices" subtitle="One section per saved device">
            <EmptyState title="No saved devices">Add a device on the Devices view. Its diagnostics appear here.</EmptyState>
          </Card>
        ) : (
          saved.map((device) => <DeviceDiagnostics key={device.id} device={device} />)
        )}

        <Card className="span-12" title="Event log" subtitle="The last 1000 events of this run, kept in memory. Newest first.">
          <div className="setting-row">
            <label className="setting-row">
              <span>Device</span>
              <Select
                value={deviceFilter}
                onChange={setDeviceFilter}
                options={[
                  { value: "", label: "All" },
                  { value: "host", label: "Host only" },
                  ...saved.map((device) => ({ value: device.id, label: device.name, group: "Devices" })),
                ]}
              />
            </label>
            <label className="setting-row">
              <span>Severity</span>
              <Select
                value={severityFilter}
                onChange={setSeverityFilter}
                options={[
                  { value: "all", label: "All" },
                  { value: "warning", label: "Warnings and errors" },
                  { value: "error", label: "Errors" },
                ]}
              />
            </label>
            <button
              className="button small quiet"
              type="button"
              disabled={busy !== null || events.length === 0}
              onClick={() =>
                act(
                  "clear",
                  async () => {
                    await invoke("clear_events");
                    setEvents([]);
                  },
                  "The event log could not be cleared."
                )
              }
            >
              Clear
            </button>
          </div>
          {eventsError && <p className="note error">The list below is out of date: {eventsError}</p>}
          {shown.length === 0 ? (
            <p className="note">{events.length === 0 ? "No events yet." : "No events match the filters."}</p>
          ) : (
            <ul className="log" aria-label="Events">
              {shown.map((event) => (
                <li key={event.seq} className="log-row">
                  <span className="log-time">{time(event.timestampMs)}</span>
                  <Status tone={SEVERITY_TONE[event.severity]}>{SEVERITY_LABEL[event.severity]}</Status>
                  <span className="log-text">
                    <strong>{nameOf(event.deviceId)}</strong> {event.message} <code>{event.code}</code>
                  </span>
                </li>
              ))}
            </ul>
          )}
        </Card>

        <Card className="span-6" title="Report" subtitle="Everything on this view as plain text">
          <Check
            label="Replace private data (serials, addresses, device ids, device names, user folders)"
            checked={redact}
            onChange={setRedact}
          />
          <div className="actions">
            <button className="button small primary" type="button" disabled={busy !== null} onClick={copyReport}>
              {busy === "copy" && <Hourglass size={16} gold={false} />}{" "}
              {busy === "copy" ? "Copying" : "Copy report"}
            </button>
            <button className="button small" type="button" disabled={busy !== null} onClick={saveReport}>
              {busy === "save" && <Hourglass size={16} gold={false} />}{" "}
              {busy === "save" ? "Saving" : "Save report"}
            </button>
            <button
              className="button small quiet"
              type="button"
              disabled={busy !== null}
              onClick={() => act("folder", () => invoke("open_diagnostics_folder").then(() => undefined), "The diagnostics folder could not be opened.")}
            >
              Open diagnostics folder
            </button>
          </div>
          {!redact && <p className="note error">The report will contain serials, addresses and device names as they are.</p>}
          {savedPath && (
            <div className="stack" role="status">
              <p className="note">Saved to {savedPath}</p>
              <div className="actions">
                <button
                  className="button small"
                  type="button"
                  disabled={busy !== null}
                  onClick={() =>
                    act("reveal", () => invoke("open_diagnostics_report", { path: savedPath, reveal: true }).then(() => undefined), "The folder could not be opened.")
                  }
                >
                  Open folder
                </button>
                <button
                  className="button small"
                  type="button"
                  disabled={busy !== null}
                  onClick={() =>
                    act("open", () => invoke("open_diagnostics_report", { path: savedPath, reveal: false }).then(() => undefined), "The report could not be opened.")
                  }
                >
                  Open report
                </button>
                <button
                  className="button small"
                  type="button"
                  disabled={busy !== null}
                  onClick={() =>
                    act(
                      "path",
                      async () => {
                        await navigator.clipboard.writeText(savedPath);
                        toast("Path copied.", "success");
                      },
                      "The path could not be copied."
                    )
                  }
                >
                  Copy path
                </button>
                <button className="button small quiet" type="button" onClick={() => setSavedPath(null)}>
                  Dismiss
                </button>
              </div>
            </div>
          )}
        </Card>

        <Card className="span-6" title="Self-tests" subtitle="Neither test injects input or changes a connection">
          <div className="actions">
            <button className="button small" type="button" disabled={busy !== null} onClick={runLoopback}>
              {busy === "loopback" && <Hourglass size={16} gold={false} />}{" "}
              {busy === "loopback" ? "Running the stream check" : "Run loopback stream check"}
            </button>
            <button className="button small" type="button" disabled={busy !== null} onClick={runUsbCheck}>
              {busy === "usb" && <Hourglass size={16} gold={false} />}{" "}
              {busy === "usb" ? "Looking for USB devices" : "Refresh USB discovery"}
            </button>
          </div>
          <Notice id="diagnostics.loopback" stateKey="explain" dismiss="forever" title="What the loopback stream check does">
            It sets up a session with a test picture, encodes it and sends it to a stand-in device on this PC. It takes a few
            seconds and uses no real device.
          </Notice>
          {loopback && (
            <>
              <div className="status-row">
                <Status tone={loopback.passed ? "ok" : "danger"}>{loopback.passed ? "Passed" : "Failed"}</Status>
                <span className="field-hint">{(loopback.durationMs / 1000).toFixed(1)} s</span>
              </div>
              <p className={`note${loopback.passed ? "" : " error"}`}>{loopback.summary}</p>
              {loopback.output && (
                <details className="disclosure">
                  <summary>Output of the check</summary>
                  <pre className="log-output">{loopback.output}</pre>
                </details>
              )}
            </>
          )}
          {usbCheck && <p className="note">USB discovery: {usbCheck}</p>}
        </Card>
      </div>
    </>
  );
}
