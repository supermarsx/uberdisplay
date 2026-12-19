"use client";

// Driver: the Windows virtual display driver, its helper service and its pipe options.
//
// The state of the driver, the service and the app's administrator rights is asked from
// Windows when the view opens and after every action, and shown at the top. A button that
// cannot work now is disabled and says why; a failure is shown in the card it happened in,
// with what was attempted, what went wrong, what to do, and the details one click away.

import Link from "next/link";
import { useCallback, useEffect, useRef, useState } from "react";
import { DisabledReason, InlineError, useLoadable } from "../components/Failure";
import { ActionIcon } from "../components/ActionIcons";
import { Notice } from "../components/Notice";
import { useToast } from "../components/Toast";
import UsbDriverCard from "../components/UsbDriverCard";
import { Card, Check, EmptyState, Field, Loading, Metric, Metrics, PageHeader, Status } from "../components/ui";
import { useHost } from "../lib/host";
import { invoke } from "../lib/tauri";
import type { DriverManagerStatus, DriverReadiness, ElevationStatus } from "../lib/types";

const TOGGLES = [
  ["hdrPlus", "HDR+", "hdr_plus"],
  ["sdr10", "SDR10", "sdr10"],
  ["logging", "Logging", "logging"],
  ["debug", "Debug logs", "debug"],
  ["customEdid", "Custom EDID", "custom_edid"],
  ["preventSpoof", "Prevent spoof", "prevent_spoof"],
  ["ceaOverride", "CEA override", "cea_override"],
  ["hardwareCursor", "Hardware cursor", "hardware_cursor"],
] as const;

type ToggleKey = (typeof TOGGLES)[number][0];

/** A failure of one action, kept so it stays in its card until it is retried or dismissed. */
type Failed = { what: string; error: unknown; retry: () => void };

const SERVICE_WORDS: Record<string, string> = {
  missing: "Not installed",
  stopped: "Installed, not running",
  changing: "Starting or stopping",
  running: "Running",
  disabled: "Turned off in Windows",
  unknown: "Unknown",
};

export default function DriverPage() {
  const { platform, backend } = useHost();
  const toast = useToast();
  const windows = platform === "windows";

  const readiness = useLoadable<DriverReadiness>("driver_readiness", undefined, { enabled: windows, intervalMs: 8000 });
  const elevation = useLoadable<ElevationStatus>("elevation_status", undefined, { enabled: windows });
  const ready = readiness.value;
  const rights = elevation.value;
  const elevated = rights?.elevated ?? false;
  const asks = !elevated;

  // ---- The driver as the service reports it; asked only while the service answers ----
  const [driverStatus, setDriverStatus] = useState<DriverManagerStatus | null>(null);
  const [statusError, setStatusError] = useState<unknown>(null);
  const [driverSettingsRaw, setDriverSettingsRaw] = useState<string | null>(null);
  const [pipeError, setPipeError] = useState<unknown>(null);
  const [serviceText, setServiceText] = useState<string | null>(null);
  const [driverToggles, setDriverToggles] = useState<Record<ToggleKey, boolean>>({
    logging: false,
    debug: false,
    hdrPlus: false,
    sdr10: false,
    customEdid: false,
    preventSpoof: false,
    ceaOverride: false,
    hardwareCursor: false,
  });
  const [driverGpuName, setDriverGpuName] = useState("");

  const servicePipe = ready?.servicePipe ?? false;
  const driverPipe = ready?.driverPipe ?? false;

  const loadDriverStatus = useCallback(async () => {
    try {
      setDriverStatus(await invoke<DriverManagerStatus>("virtual_driver_status"));
      setStatusError(null);
    } catch (err) {
      setDriverStatus(null);
      setStatusError(err);
    }
  }, []);

  const loadDriverPipe = useCallback(async () => {
    try {
      const settings = await invoke<string | null>("driver_pipe_get_settings");
      setDriverSettingsRaw(settings ?? null);
      setPipeError(null);
      if (settings) {
        setDriverToggles((prev) => ({ ...prev, debug: /DEBUG=true/i.test(settings), logging: /LOG=true/i.test(settings) }));
      }
    } catch (err) {
      setPipeError(err);
    }
  }, []);

  // Each is asked only when its pipe is there, so opening the view never fails by itself.
  useEffect(() => {
    if (servicePipe) {
      void loadDriverStatus();
    } else {
      setDriverStatus(null);
      setStatusError(null);
    }
  }, [servicePipe, loadDriverStatus]);
  useEffect(() => {
    if (driverPipe) {
      void loadDriverPipe();
    } else {
      setDriverSettingsRaw(null);
      setPipeError(null);
    }
  }, [driverPipe, loadDriverPipe]);

  // ---- Actions: one at a time, each failure kept in its card ----
  const [busy, setBusy] = useState<string | null>(null);
  const running = useRef(false);
  const [driverFailed, setDriverFailed] = useState<Failed | null>(null);
  const [serviceFailed, setServiceFailed] = useState<Failed | null>(null);
  const [optionFailed, setOptionFailed] = useState<Failed | null>(null);
  const [rightsFailed, setRightsFailed] = useState<Failed | null>(null);

  const reloadReadiness = readiness.reload;
  const reloadElevation = elevation.reload;
  const refreshAll = useCallback(() => {
    reloadReadiness();
    reloadElevation();
  }, [reloadReadiness, reloadElevation]);

  const act = async (
    name: string,
    what: string,
    setFailed: (failed: Failed | null) => void,
    work: () => Promise<void>,
    done: string | null
  ) => {
    if (running.current) {
      return;
    }
    running.current = true;
    setBusy(name);
    setFailed(null);
    try {
      await work();
      if (done) {
        toast(done, "success");
      }
    } catch (error) {
      setFailed({ what, error, retry: () => void act(name, what, setFailed, work, done) });
    } finally {
      running.current = false;
      setBusy(null);
      refreshAll();
    }
  };

  const driverAction = (action: "install" | "uninstall" | "enable" | "disable", what: string, done: string) =>
    act(
      `driver-${action}`,
      what,
      setDriverFailed,
      async () => {
        await invoke("virtual_driver_action", { action });
        if (servicePipe) {
          await loadDriverStatus();
        }
      },
      done
    );

  const serviceAction = (action: "install" | "start" | "stop", what: string, done: string) =>
    act(`service-${action}`, what, setServiceFailed, () => invoke(`${action}_vdd_service`), done);

  const queryService = () =>
    act(
      "service-query",
      "Reading the service state from Windows",
      setServiceFailed,
      async () => setServiceText((await invoke<string>("query_vdd_service")) ?? ""),
      null
    );

  const setToggle = (key: ToggleKey, option: string, label: string, enabled: boolean) =>
    act(
      `option-${key}`,
      `Turning ${label} ${enabled ? "on" : "off"}`,
      setOptionFailed,
      async () => {
        await invoke("driver_pipe_set_toggle", { option, enabled });
        setDriverToggles((prev) => ({ ...prev, [key]: enabled }));
      },
      `${label} is ${enabled ? "on" : "off"}.`
    );

  const setGpu = (event: React.FormEvent) => {
    event.preventDefault();
    void act(
      "option-gpu",
      "Setting the graphics adapter of the driver",
      setOptionFailed,
      () => invoke("driver_pipe_set_gpu", { name: driverGpuName.trim() }),
      "The driver's graphics adapter was set."
    );
  };

  const setStartElevated = (enabled: boolean) =>
    act(
      "start-elevated",
      "Changing whether the app starts with administrator rights",
      setRightsFailed,
      async () => {
        await invoke<ElevationStatus>("set_start_elevated", { enabled });
      },
      enabled ? "The app asks for administrator rights each time it starts." : "The app starts without administrator rights."
    );

  const restartElevated = () =>
    act("restart-elevated", "Restarting the app with administrator rights", setRightsFailed, () => invoke("restart_as_administrator"), null);

  const header = (
    <PageHeader
      eyebrow="Driver"
      title="Virtual display driver"
      lede="Install, turn on and inspect the driver that gives Windows an extra display to stream."
    />
  );

  if (!windows) {
    return (
      <>
        {header}
        {backend === "loading" ? (
          <Loading>Checking host platform</Loading>
        ) : (
          <EmptyState title="Windows only">
            The virtual display driver and its service exist only on Windows hosts.
            {platform !== "unknown" ? ` This host reports ${platform}.` : " This window has no host backend."}
          </EmptyState>
        )}
      </>
    );
  }

  const manageBlocked = ready?.manageBlocked ?? null;
  // Without the service, the same driver step runs with administrator permission instead.
  const driverNeedsPrompt = !servicePipe && asks;
  const optionsBlocked = ready
    ? ready.displayBlocked
      ? "The virtual display driver is not running, so its options cannot be read or changed."
      : null
    : "The driver state is not known yet.";
  const installed = driverStatus?.installed ?? null;
  const anyBusy = busy !== null;

  return (
    <>
      {header}

      {readiness.loading && <Loading>Checking the driver and its service</Loading>}
      {readiness.error !== null && (
        <InlineError
          what="The state of the driver and its service could not be read."
          error={readiness.error}
          onRetry={() => void readiness.reload()}
          retrying={readiness.busy}
          stale={ready !== null}
        />
      )}
      {ready && (
        <Notice id="driver.readiness" stateKey={ready.state} tone={ready.state === "ready" ? "ok" : "warning"} title={ready.headline}>
          {ready.explanation}
        </Notice>
      )}
      {rights && (
        <Notice
          id="driver.elevation"
          stateKey={`${rights.elevated}/${rights.canElevate}/${rights.uacEnabled}`}
          tone={rights.elevated ? "ok" : "info"}
          title={rights.headline}
          dismiss="forever"
        >
          {rights.explanation}
        </Notice>
      )}

      <div className="grid">
        <Card className="span-7 wide-6" title="Driver" subtitle="The virtual display driver itself" busy={busy?.startsWith("driver-") ?? false}>
          <div className="status-row">
            <Status tone={driverPipe ? "ok" : "idle"}>{driverPipe ? "Driver running" : "Driver not running"}</Status>
            <Status tone={installed ? "ok" : "idle"}>
              {installed === null ? "Installed: not known without the service" : installed ? "Driver installed" : "Driver not installed"}
            </Status>
          </div>
          <Metrics>
            <Metric label="Installed">{installed === null ? "Not known" : installed ? "Yes" : "No"}</Metric>
            <Metric label="State">{driverStatus?.status ?? (driverPipe ? "running" : "not known")}</Metric>
            <Metric label="Device">{driverStatus?.details?.friendlyName ?? "—"}</Metric>
            <Metric label="Answers">{driverPipe ? "Yes" : "No"}</Metric>
          </Metrics>
          {statusError !== null && (
            <InlineError what="The driver's state could not be read from the service." error={statusError} onRetry={() => void loadDriverStatus()} severity="warning" />
          )}
          {driverFailed && (
            <InlineError what={`${driverFailed.what} did not work.`} error={driverFailed.error} onRetry={driverFailed.retry} retryLabel="Try again" retrying={anyBusy} onDismiss={() => setDriverFailed(null)} />
          )}
          <div className="actions">
            <DisabledReason reason={installed === true ? "The driver is already installed." : null}>
              <button
                className="button"
                type="button"
                disabled={anyBusy || installed === true}
                title={driverNeedsPrompt ? "Asks for administrator permission" : undefined}
                onClick={() => driverAction("install", "Installing the virtual display driver", "The virtual display driver was installed.")}
              >
                <ActionIcon action="install" admin={driverNeedsPrompt} />
                {busy === "driver-install" ? "Installing" : "Install"}
              </button>
            </DisabledReason>
            <DisabledReason reason={installed === false ? "Install the driver first." : driverStatus?.status === "enabled" ? "The driver is already on." : null}>
              <button
                className="button"
                type="button"
                disabled={anyBusy || installed === false || driverStatus?.status === "enabled"}
                title={driverNeedsPrompt ? "Asks for administrator permission" : undefined}
                onClick={() => driverAction("enable", "Turning the virtual display driver on", "The virtual display driver is on.")}
              >
                <ActionIcon action="enable" admin={driverNeedsPrompt} />
                {busy === "driver-enable" ? "Turning on" : "Turn on"}
              </button>
            </DisabledReason>
            <DisabledReason reason={installed === false ? "Install the driver first." : driverStatus?.status === "disabled" ? "The driver is already off." : null}>
              <button
                className="button"
                type="button"
                disabled={anyBusy || installed === false || driverStatus?.status === "disabled"}
                title={driverNeedsPrompt ? "Asks for administrator permission" : undefined}
                onClick={() => driverAction("disable", "Turning the virtual display driver off", "The virtual display driver is off.")}
              >
                <ActionIcon action="disable" admin={driverNeedsPrompt} />
                {busy === "driver-disable" ? "Turning off" : "Turn off"}
              </button>
            </DisabledReason>
            <DisabledReason reason={installed === false ? "The driver is not installed." : null}>
              <button
                className="button quiet"
                type="button"
                disabled={anyBusy || installed === false}
                title={driverNeedsPrompt ? "Asks for administrator permission" : undefined}
                onClick={() => driverAction("uninstall", "Removing the virtual display driver", "The virtual display driver was removed.")}
              >
                <ActionIcon action="remove" admin={driverNeedsPrompt} />
                {busy === "driver-uninstall" ? "Removing" : "Remove"}
              </button>
            </DisabledReason>
            <button className="button quiet" type="button" disabled={readiness.busy} onClick={() => void refreshAll()}>
              <ActionIcon action="refresh" />
              {readiness.busy ? "Checking" : "Check again"}
            </button>
          </div>
          {manageBlocked && (
            <p className="note">
              {manageBlocked} Until then, each driver step above runs by itself with administrator permission: Windows asks first.
            </p>
          )}
          {driverSettingsRaw && <p className="note mono">Driver answer: {driverSettingsRaw}</p>}
        </Card>

        <Card
          className="span-5 wide-6"
          title="Driver service"
          subtitle="The helper that installs and switches the driver"
          busy={busy?.startsWith("service-") ?? false}
        >
          <Metrics>
            <Metric label="Service">{ready ? SERVICE_WORDS[ready.service] ?? ready.service : "Not known"}</Metric>
            <Metric label="Answers">{servicePipe ? "Yes" : "No"}</Metric>
          </Metrics>
          {serviceFailed && (
            <InlineError what={`${serviceFailed.what} did not work.`} error={serviceFailed.error} onRetry={serviceFailed.retry} retryLabel="Try again" retrying={anyBusy} onDismiss={() => setServiceFailed(null)} />
          )}
          <div className="actions">
            <DisabledReason reason={ready && !ready.canInstallService ? "The service is already installed." : null}>
              <button
                className="button"
                type="button"
                disabled={anyBusy || (ready !== null && !ready.canInstallService)}
                title={asks ? "Asks for administrator permission" : undefined}
                onClick={() => serviceAction("install", "Installing the driver service", "The driver service was installed. Start it next.")}
              >
                <ActionIcon action="install" admin={asks} />
                {busy === "service-install" ? "Installing" : "Install service"}
              </button>
            </DisabledReason>
            <DisabledReason
              reason={ready && !ready.canStartService ? (ready.service === "missing" ? "Install the service first." : ready.service === "disabled" ? "The service is turned off in Windows Services." : "The service is already running.") : null}
            >
              <button
                className="button"
                type="button"
                disabled={anyBusy || (ready !== null && !ready.canStartService)}
                title={asks ? "Asks for administrator permission" : undefined}
                onClick={() => serviceAction("start", "Starting the driver service", "The driver service was started.")}
              >
                <ActionIcon action="start" admin={asks} />
                {busy === "service-start" ? "Starting" : "Start service"}
              </button>
            </DisabledReason>
            <DisabledReason reason={ready && !ready.canStopService ? "The service is not running." : null}>
              <button
                className="button"
                type="button"
                disabled={anyBusy || (ready !== null && !ready.canStopService)}
                title={asks ? "Asks for administrator permission" : undefined}
                onClick={() => serviceAction("stop", "Stopping the driver service", "The driver service was stopped.")}
              >
                <ActionIcon action="stop" admin={asks} />
                {busy === "service-stop" ? "Stopping" : "Stop service"}
              </button>
            </DisabledReason>
            <DisabledReason reason={ready?.service === "missing" ? "The service is not installed." : null}>
              <button className="button quiet" type="button" disabled={anyBusy || ready?.service === "missing"} onClick={queryService}>
                <ActionIcon action="details" />
                Show Windows&apos; report
              </button>
            </DisabledReason>
          </div>
          {asks && (
            <p className="note">
              <ActionIcon action="elevate" admin />
              Asks for administrator permission: Windows shows its own prompt, and nothing is changed if it is declined.
            </p>
          )}
          {serviceText && <pre className="note mono">{serviceText}</pre>}
        </Card>

        <Card className="span-7 wide-6" title="Administrator rights" subtitle="Needed to install or change the driver and its service">
          {elevation.error !== null && (
            <InlineError what="Whether the app has administrator rights could not be read." error={elevation.error} onRetry={() => void elevation.reload()} />
          )}
          {rightsFailed && (
            <InlineError what={`${rightsFailed.what} did not work.`} error={rightsFailed.error} onRetry={rightsFailed.retry} retryLabel="Try again" retrying={anyBusy} onDismiss={() => setRightsFailed(null)} />
          )}
          <Metrics>
            <Metric label="This app">{rights ? (rights.elevated ? "Has administrator rights" : "No administrator rights") : "Not known"}</Metric>
            <Metric label="This account">
              {rights ? (rights.canElevate ? "Can approve the prompt" : "Needs an administrator's password") : "Not known"}
            </Metric>
            <Metric label="User Account Control">{rights?.uacEnabled == null ? "Not known" : rights.uacEnabled ? "On" : "Off"}</Metric>
          </Metrics>
          <Check
            label="Start with administrator rights"
            checked={rights?.startElevated ?? false}
            disabled={anyBusy || rights === null}
            onChange={setStartElevated}
          />
          <p className="note">
            Off unless turned on here. When on, the app restarts itself with administrator rights each time it starts, with one Windows
            prompt per start. Driver and service actions then need no further prompts, and remote input reaches windows that run as
            administrator. The cost: files cannot be dragged into the app from normal windows, and everything the app does then runs with
            full rights.
          </p>
          <div className="actions">
            <DisabledReason reason={elevated ? "The app already has administrator rights." : null}>
              <button
                className="button"
                type="button"
                disabled={anyBusy || elevated || rights === null}
                title="Asks for administrator permission"
                onClick={restartElevated}
              >
                <ActionIcon action="elevate" admin />
                {busy === "restart-elevated" ? "Waiting for Windows" : "Restart as administrator now"}
              </button>
            </DisabledReason>
          </div>
          <p className="note">Connected devices are disconnected by the restart and reconnect afterwards.</p>
        </Card>

        <Card className="span-5 wide-6" title="Driver options" subtitle="HDR, logging and driver flags, sent to the driver">
          {optionsBlocked && (
            <p className="note">
              {optionsBlocked} {ready?.displayBlocked ? "Install or turn on the driver above first." : ""}
            </p>
          )}
          {pipeError !== null && (
            <InlineError what="The driver's options could not be read." error={pipeError} onRetry={() => void loadDriverPipe()} severity="warning" />
          )}
          {optionFailed && (
            <InlineError what={`${optionFailed.what} did not work.`} error={optionFailed.error} onRetry={optionFailed.retry} retryLabel="Try again" retrying={anyBusy} onDismiss={() => setOptionFailed(null)} />
          )}
          <div className="checks">
            {TOGGLES.map(([key, label, option]) => (
              <Check
                key={key}
                label={label}
                checked={driverToggles[key]}
                disabled={anyBusy || optionsBlocked !== null}
                onChange={(checked) => setToggle(key, option, label, checked)}
              />
            ))}
          </div>
          <hr className="rule" />
          <form className="stack" onSubmit={setGpu}>
            <Field label="GPU name" hint="Exact adapter name from Windows display settings.">
              <input
                className="input"
                value={driverGpuName}
                disabled={optionsBlocked !== null}
                onChange={(event) => setDriverGpuName(event.target.value)}
                placeholder="NVIDIA GeForce"
              />
            </Field>
            <div className="actions">
              <DisabledReason reason={optionsBlocked ? "The driver is not running." : driverGpuName.trim() === "" ? "Type the adapter's name first." : null}>
                <button className="button" type="submit" disabled={anyBusy || optionsBlocked !== null || driverGpuName.trim() === ""}>
                  <ActionIcon action="configure" />
                  {busy === "option-gpu" ? "Applying" : "Apply GPU"}
                </button>
              </DisabledReason>
            </div>
          </form>
          <p className="note">
            Virtual displays are created and removed on the <Link href="/display">Display</Link> view.
          </p>
        </Card>

        <UsbDriverCard backend={backend === "online"} />
      </div>
    </>
  );
}
