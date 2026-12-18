"use client";

// Diagnostics: live signals from the capture and encode pipeline, the host event log,
// and the displays the host can see.

import { useCallback, useEffect, useState } from "react";
import { useToast } from "../components/Toast";
import { Card, EmptyState, Loading, Metric, Metrics, PageHeader, Status } from "../components/ui";
import { titleCase, useHost } from "../lib/host";
import { invoke } from "../lib/tauri";
import type { DisplayInfo, HostLogEntry } from "../lib/types";

type LoadState = "loading" | "ready" | "error";

export default function DiagnosticsPage() {
  const { status, stats: sessionStats, lifecycle, connected } = useHost();
  const toast = useToast();
  const [logs, setLogs] = useState<HostLogEntry[]>([]);
  const [logState, setLogState] = useState<LoadState>("loading");
  const [displays, setDisplays] = useState<DisplayInfo[]>([]);
  const [displayState, setDisplayState] = useState<LoadState>("loading");
  const [openLog, setOpenLog] = useState<string | null>(null);

  const loadLogs = useCallback(async () => {
    try {
      const data = await invoke<HostLogEntry[]>("list_logs");
      setLogs(data.slice().reverse());
      setLogState("ready");
    } catch (_error) {
      setLogs([]);
      setLogState("error");
    }
  }, []);

  const loadDisplays = useCallback(async () => {
    try {
      const data = await invoke<DisplayInfo[]>("list_displays");
      setDisplays(data ?? []);
      setDisplayState("ready");
    } catch (_error) {
      setDisplays([]);
      setDisplayState("error");
    }
  }, []);

  useEffect(() => {
    loadLogs();
    loadDisplays();
  }, [loadLogs, loadDisplays]);

  const handleExportLogs = async () => {
    try {
      const path = await invoke<string>("export_logs");
      toast(`Logs exported to ${path}`, "success");
    } catch (err) {
      toast("Unable to export logs.", "error");
      console.error(err);
    }
  };

  const handleExportDiagnostics = async () => {
    try {
      const path = await invoke<string>("export_diagnostics");
      toast(`Diagnostics exported to ${path}`, "success");
    } catch (err) {
      toast("Unable to export diagnostics.", "error");
      console.error(err);
    }
  };

  const handleLogDetails = async (key: string, message: string) => {
    const opening = openLog !== key;
    setOpenLog(opening ? key : null);
    if (!opening) {
      return;
    }
    try {
      await invoke("record_action", { message: `Viewed log details: ${message}` });
    } catch (err) {
      console.error(err);
    }
  };

  const handleClearLogView = async () => {
    try {
      await invoke("clear_logs");
      setLogs([]);
      toast("Event log cleared.", "success");
    } catch (err) {
      toast("Unable to clear logs.", "error");
      console.error(err);
    }
  };

  const formatTimestamp = (timestamp: number) => {
    if (!timestamp) {
      return "Just now";
    }
    return new Date(timestamp * 1000).toLocaleTimeString();
  };

  const formatFullTimestamp = (timestamp: number) =>
    timestamp ? new Date(timestamp * 1000).toLocaleString() : "No timestamp recorded";

  return (
    <>
      <PageHeader
        eyebrow="Diagnostics"
        title="Signals and event log"
        lede="What the capture and encode pipeline is doing, and what the host has recorded."
      >
        <button className="button" type="button" onClick={handleExportLogs}>
          Export logs
        </button>
        <button className="button primary" type="button" onClick={handleExportDiagnostics}>
          Export diagnostics
        </button>
      </PageHeader>

      <Card title="Live signals" subtitle="Connection, capture and encoder telemetry, refreshed every few seconds">
        <div className="status-row">
          <Status tone={status.driver.installed ? "ok" : "warn"}>
            {status.driver.installed ? "Driver ready" : "Driver missing"}
          </Status>
          <Status tone={sessionStats.fps > 0 ? "ok" : "idle"}>
            {sessionStats.fps > 0 ? "Encoder running" : "Encoder standby"}
          </Status>
          <Status tone={status.transport.tcpListening ? "ok" : "warn"}>
            {status.transport.tcpListening ? "Port 1445 open" : "Port 1445 not open"}
          </Status>
          <Status tone={connected ? "ok" : "idle"}>{connected ? "Device connected" : "No device connected"}</Status>
        </div>
        <Metrics>
          <Metric label="Session">{titleCase(lifecycle)}</Metric>
          <Metric label="Port 1445 connections">{status.transport.tcpConnections}</Metric>
          <Metric label="Encoder fps">{sessionStats.fps.toFixed(1)}</Metric>
          <Metric label="Bitrate">{sessionStats.bitrateKbps} kbps</Metric>
          <Metric label="Frames sent / acked">
            {sessionStats.framesSent} / {sessionStats.framesAcked}
          </Metric>
          <Metric label="Queue depth">{sessionStats.queueDepth}</Metric>
          <Metric label="Last frame">{sessionStats.lastFrameBytes} bytes</Metric>
          <Metric label="DXGI timeouts">{sessionStats.dxgiTimeouts}</Metric>
          <Metric label="DXGI access lost">{sessionStats.dxgiAccessLost}</Metric>
          <Metric label="DXGI failures">{sessionStats.dxgiFailures}</Metric>
          <Metric label="Capture path" hint="SDR pipeline; source HDR is not preserved">
            {sessionStats.capturePath}
          </Metric>
          <Metric label="Capture scale">{sessionStats.captureScale}</Metric>
        </Metrics>
      </Card>

      <div className="grid">
        <Card
          className="span-7"
          title="Event log"
          subtitle={logState === "ready" ? `${logs.length} events, newest first` : "Most recent host events"}
          busy={logState === "loading"}
          actions={
            <>
              <button className="button small quiet" type="button" onClick={loadLogs}>
                Refresh
              </button>
              <button
                className="button small quiet danger"
                type="button"
                disabled={logs.length === 0}
                onClick={handleClearLogView}
              >
                Clear log
              </button>
            </>
          }
        >
          {logState === "loading" && <Loading>Reading the event log</Loading>}
          {logState === "error" && (
            <EmptyState
              title="The event log could not be read"
              actions={
                <button className="button small" type="button" onClick={loadLogs}>
                  Try again
                </button>
              }
            >
              The host backend did not answer.
            </EmptyState>
          )}
          {logState === "ready" && logs.length === 0 && (
            <EmptyState title="No events recorded">
              Connections, session changes and errors appear here as they happen.
            </EmptyState>
          )}
          {logState === "ready" && logs.length > 0 && (
            <div className="table-wrap tall" tabIndex={0} role="region" aria-label="Event log">
              <table>
                <thead>
                  <tr>
                    <th scope="col" className="fit">
                      Time
                    </th>
                    <th scope="col">Event</th>
                    <th scope="col" className="fit">
                      <span className="sr-only">Details</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {logs.map((entry, index) => {
                    const key = `${entry.timestamp}-${entry.message}-${index}`;
                    const open = openLog === key;
                    return (
                      <tr key={key}>
                        <td className="num muted">{formatTimestamp(entry.timestamp)}</td>
                        <td className="log-message">
                          {entry.message}
                          {open && (
                            <p className="note">
                              {formatFullTimestamp(entry.timestamp)}. Entry {logs.length - index} of {logs.length}.
                            </p>
                          )}
                        </td>
                        <td className="fit">
                          <button
                            className="button small quiet"
                            type="button"
                            aria-expanded={open}
                            onClick={() => handleLogDetails(key, entry.message)}
                          >
                            Details
                          </button>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </Card>

        <Card
          className="span-5"
          title="Displays"
          subtitle="Detected physical and virtual outputs"
          busy={displayState === "loading"}
          actions={
            <button className="button small quiet" type="button" onClick={loadDisplays}>
              Refresh
            </button>
          }
        >
          {displayState === "loading" && <Loading>Looking for displays</Loading>}
          {displayState !== "loading" && displays.length === 0 && (
            <EmptyState title="No displays detected">
              {displayState === "error"
                ? "The host backend did not answer."
                : "Check driver installation or permissions."}
            </EmptyState>
          )}
          {displays.length > 0 && (
            <ul className="rows">
              {displays.map((display) => (
                <li key={display.id}>
                  <div className="row-main">
                    <span className="row-title">{display.name || display.id}</span>
                    <span className="row-meta">
                      {display.width} x {display.height} @ {display.refreshHz} Hz
                    </span>
                    <span className="tags">
                      {display.primary && <span className="tag on">Primary</span>}
                      {display.active && <span className="tag on">Active</span>}
                      {display.isVirtual && <span className="tag">Virtual</span>}
                    </span>
                    <span className="row-meta">
                      {display.color
                        ? `Source output: ${display.color.outputColorSpace}${display.color.outputBitsPerColor ? `, ${display.color.outputBitsPerColor} bpc` : ""} (monitor output only)`
                        : "Source color unavailable"}
                    </span>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </Card>
      </div>
    </>
  );
}
