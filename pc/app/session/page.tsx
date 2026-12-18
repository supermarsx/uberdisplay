"use client";

// Session: the display stream to the active device, starting and stopping it, and a manual
// connection over Wi-Fi or USB with a custom stream request.

import Link from "next/link";
import { useState } from "react";
import ConnectionFields, { useUsbDevices } from "../components/ConnectionFields";
import { useToast } from "../components/Toast";
import { Hourglass, Card, Metric, Metrics, PageHeader, Status, type Tone } from "../components/ui";
import { titleCase, useHost, useSessionSnapshot } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import { defaultConnectParams, type CodecSelection, type ConnectParams, type DeviceView } from "../lib/types";

const LIFECYCLE_TONE: Record<string, Tone> = {
  idle: "idle",
  connecting: "busy",
  configured: "ok",
  streaming: "ok",
  error: "danger",
};

export default function SessionPage() {
  const host = useHost();
  const { status, stats, inputStatus, connected, lifecycle, activeDevice, connectedDevices, connectError } = host;
  const toast = useToast();
  const snapshot = useSessionSnapshot();
  const usb = useUsbDevices();
  const [tcpForm, setTcpForm] = useState<ConnectParams>(defaultConnectParams);
  const [codecSelection, setCodecSelection] = useState<CodecSelection | null>(null);
  const [connecting, setConnecting] = useState(false);

  const handleStartSession = async () => {
    try {
      await host.startSession();
      toast("Session start requested.", "success");
    } catch (err) {
      toast(describeError(err, "Unable to start session."), "error");
      console.error(err);
    }
  };

  const handleStopSession = async () => {
    try {
      await host.stopSession();
      toast("Session stopped.", "success");
    } catch (err) {
      toast(describeError(err, "Unable to stop session."), "error");
      console.error(err);
    }
  };

  const handleTcpConnect = async (event: React.FormEvent) => {
    event.preventDefault();
    const overUsb = tcpForm.transport === "usb";
    setConnecting(true);
    try {
      const selection = await host.connect(tcpForm);
      setCodecSelection(selection);
      toast(`${overUsb ? "USB" : "TCP"} connected. Selected codec: ${selection.codecName}.`, "success");
    } catch (err) {
      toast(describeError(err, overUsb ? "Unable to connect via USB." : "Unable to connect via TCP."), "error");
      console.error(err);
    } finally {
      setConnecting(false);
    }
  };

  const handleTcpDisconnect = async () => {
    try {
      await host.disconnect();
      toast("Session disconnected.", "success");
    } catch (err) {
      toast("Unable to disconnect the session.", "error");
      console.error(err);
    }
  };

  const streaming = lifecycle === "streaming";
  const liveDevice = activeDevice?.state === "connected" ? activeDevice : undefined;
  const video = liveDevice?.video ?? null;

  const handleActiveChange = async (deviceId: string) => {
    try {
      host.setDevices((await invoke<DeviceView[]>("set_active_device", { deviceId: deviceId || null })) ?? []);
      await host.refreshStatus();
      toast(deviceId ? "Stream target changed." : "Stream target cleared.", "success");
    } catch (err) {
      toast(describeError(err, "Unable to change the stream target."), "error");
      console.error(err);
    }
  };
  const injectedInputs = inputStatus?.effective.enableInput
    ? [
        inputStatus.effective.keyboard ? "Keyboard" : null,
        inputStatus.effective.touch ? "Touch" : null,
        inputStatus.effective.pen ? "Pen" : null,
      ].filter((label): label is string => label !== null)
    : [];
  const inputBlocked = Boolean(inputStatus?.keyboardError || inputStatus?.pointerError);
  const inputChip = inputBlocked
    ? "Input blocked"
    : injectedInputs.length > 0
      ? `Input: ${injectedInputs.join(" + ")}`
      : "Input off";
  const manualError = connectError;

  return (
    <>
      <PageHeader
        eyebrow="Session"
        title="Stream to the device"
        lede="Connect, then start the session to send this PC's display. Stopping keeps the connection open."
      >
        {streaming ? (
          <button className="button" type="button" onClick={handleStopSession}>
            Stop session
          </button>
        ) : (
          <button className="button primary" type="button" onClick={handleStartSession}>
            Start session
          </button>
        )}
        <button className="button" type="button" onClick={handleTcpDisconnect}>
          Disconnect
        </button>
      </PageHeader>

      <div className="grid">
        <Card
          className="span-7 wide-6"
          title="Session status"
          subtitle={
            connected
              ? liveDevice
                ? streaming
                  ? `Streaming to ${liveDevice.name}`
                  : `Connected to ${liveDevice.name}, not streaming`
                : "Connected"
              : "No device connected"
          }
        >
          <div className="status-row">
            <Status tone={LIFECYCLE_TONE[lifecycle] ?? "idle"}>Session {titleCase(lifecycle).toLowerCase()}</Status>
            <Status tone={connected ? "ok" : "idle"}>{connected ? "Device connected" : "Not connected"}</Status>
            <Status tone={inputBlocked ? "danger" : injectedInputs.length > 0 ? "ok" : "idle"}>{inputChip}</Status>
          </div>
          {inputStatus?.keyboardError && (
            <p className="note error">Keyboard injection failed: {inputStatus.keyboardError}</p>
          )}
          {inputStatus?.pointerError && (
            <p className="note error">Touch/pen injection failed: {inputStatus.pointerError}</p>
          )}
          {inputStatus && !inputBlocked && injectedInputs.length === 0 && (
            <p className="note">
              Input from the device is not injected. Turn it on under <Link href="/input">Input</Link>.
            </p>
          )}
          {!connected && (
            <p className="note">
              Start session needs a connected device with a negotiated codec. Use Stream here on the{" "}
              <Link href="/">Devices</Link> view, or connect below.
            </p>
          )}
          {connectedDevices.length > 0 && (
            <label className="field">
              <span className="field-label">Stream target</span>
              <select
                className="input"
                value={activeDevice?.id ?? ""}
                onChange={(event) => handleActiveChange(event.target.value)}
              >
                {!activeDevice && <option value="">None</option>}
                {activeDevice && activeDevice.state !== "connected" && (
                  <option value={activeDevice.id}>{activeDevice.name} (not connected)</option>
                )}
                {connectedDevices.map((device) => (
                  <option key={device.id} value={device.id}>
                    {device.name}
                  </option>
                ))}
              </select>
              <span className="field-hint">
                The display streams to one device at a time. Changing this stops a stream to another device; the other
                devices stay connected for keyboard, macro pad, touch and pen input.
              </span>
            </label>
          )}
          <Metrics>
            <Metric label="Frame rate">{stats.fps.toFixed(1)} fps</Metric>
            <Metric label="Bitrate">{stats.bitrateKbps} kbps</Metric>
            <Metric label="Frames sent / acked">
              {stats.framesSent} / {stats.framesAcked}
            </Metric>
            <Metric label="Queue depth">{stats.queueDepth}</Metric>
            <Metric label="Codec" hint={connected && snapshot.encoderBackend ? `${snapshot.encoderBackend} encoder` : undefined}>
              {connected ? video?.codec ?? snapshot.codecName ?? "—" : "—"}
            </Metric>
            <Metric label="Stream" hint={`Frame rate cap ${status.settings.refreshCapHz} fps`}>
              {connected && video ? `${video.width} × ${video.height}` : "—"}
            </Metric>
          </Metrics>
          {inputStatus?.usb && (
            <p className="note">
              USB session: 127.0.0.1:{inputStatus.usb.localPort} forwarded to {inputStatus.usb.serial} port{" "}
              {inputStatus.usb.devicePort}.
            </p>
          )}
        </Card>

        <Card
          className="span-5 wide-6"
          title="Manual connection"
          subtitle="Connect over Wi-Fi or USB and ask for a custom stream size"
        >
          <form className="stack" onSubmit={handleTcpConnect}>
            <div className="form-grid">
              <ConnectionFields
                part="endpoint"
                value={tcpForm}
                usbDevices={usb.usbDevices}
                onChange={setTcpForm}
                onTransportChange={(transport) => {
                  host.clearConnectError();
                  usb.clearUsbError();
                  if (transport === "usb") {
                    usb.refreshUsbDevices();
                  }
                }}
              />
            </div>
            <details className="disclosure">
              <summary>Stream request</summary>
              <div className="disclosure-body">
                <div className="form-grid">
                  <ConnectionFields part="stream" value={tcpForm} usbDevices={usb.usbDevices} onChange={setTcpForm} />
                </div>
              </div>
            </details>
            {(manualError || usb.usbError) && <p className="note error">{manualError ?? usb.usbError}</p>}
            {codecSelection && (
              <p className="note">
                Negotiated codec: {codecSelection.codecName} (host {codecSelection.hostMask}, client{" "}
                {codecSelection.clientMask})
              </p>
            )}
            <div className="actions end">
              {tcpForm.transport === "usb" && (
                <button className="button quiet" type="button" disabled={usb.usbLoading} onClick={usb.refreshUsbDevices}>
                  Refresh USB devices
                </button>
              )}
              <button className="button" type="button" onClick={handleTcpDisconnect}>
                Disconnect
              </button>
              <button
                className="button primary"
                type="submit"
                disabled={connecting || (tcpForm.transport === "wifi" && !tcpForm.host.trim())}
              >
                {connecting && <Hourglass size={16} gold={false} />}{" "}
                {connecting ? "Connecting" : "Connect and configure"}
              </button>
            </div>
          </form>
        </Card>
      </div>
    </>
  );
}
