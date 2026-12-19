"use client";

// Driver: the Windows virtual display driver, its service and its pipe options.

import { useCallback, useEffect, useState } from "react";
import { useToast } from "../components/Toast";
import UsbDriverCard from "../components/UsbDriverCard";
import { Card, Check, EmptyState, Field, Loading, Metric, Metrics, PageHeader, Status } from "../components/ui";
import { useHost } from "../lib/host";
import { invoke } from "../lib/tauri";
import type { DriverManagerStatus } from "../lib/types";

const TOGGLES = [
  ["hdrPlus", "HDR+"],
  ["sdr10", "SDR10"],
  ["logging", "Logging"],
  ["debug", "Debug logs"],
  ["customEdid", "Custom EDID"],
  ["preventSpoof", "Prevent spoof"],
  ["ceaOverride", "CEA override"],
  ["hardwareCursor", "Hardware cursor"],
] as const;

type ToggleKey = (typeof TOGGLES)[number][0];

export default function DriverPage() {
  const { platform, backend } = useHost();
  const toast = useToast();
  const [driverStatus, setDriverStatus] = useState<DriverManagerStatus | null>(null);
  const [serviceStatus, setServiceStatus] = useState<string | null>(null);
  const [driverPing, setDriverPing] = useState<boolean | null>(null);
  const [driverSettingsRaw, setDriverSettingsRaw] = useState<string | null>(null);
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
  const [loading, setLoading] = useState(true);

  const loadDriverStatus = useCallback(async () => {
    try {
      const data = await invoke<DriverManagerStatus>("virtual_driver_status");
      setDriverStatus(data);
    } catch (_error) {
      setDriverStatus(null);
    }
  }, []);

  const loadDriverPipe = useCallback(async () => {
    try {
      const ping = await invoke<boolean>("driver_pipe_ping");
      const settings = await invoke<string | null>("driver_pipe_get_settings");
      setDriverPing(ping);
      setDriverSettingsRaw(settings ?? null);
      if (settings) {
        setDriverToggles((prev) => ({
          ...prev,
          debug: /DEBUG=true/i.test(settings),
          logging: /LOG=true/i.test(settings),
        }));
      }
    } catch (_error) {
      setDriverPing(false);
    }
  }, []);

  useEffect(() => {
    if (platform !== "windows") {
      return;
    }
    let cancelled = false;
    Promise.all([loadDriverStatus(), loadDriverPipe()]).finally(() => {
      if (!cancelled) {
        setLoading(false);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [platform, loadDriverStatus, loadDriverPipe]);

  const handleDriverAction = async (action: string) => {
    try {
      await invoke("virtual_driver_action", { action });
      toast(`Driver action: ${action}.`, "success");
      loadDriverStatus();
      loadDriverPipe();
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      if (detail.includes("pipe unavailable")) {
        toast("Service not running. Install and start the VDD service.", "error");
      } else {
        toast("Unable to run driver action.", "error");
      }
      console.error(err);
    }
  };

  const handleServiceAction = async (action: "install" | "start" | "stop" | "query") => {
    try {
      if (action === "install") {
        await invoke("install_vdd_service");
        toast("Service install requested.", "success");
      } else if (action === "start") {
        await invoke("start_vdd_service");
        toast("Service start requested.", "success");
      } else if (action === "stop") {
        await invoke("stop_vdd_service");
        toast("Service stop requested.", "success");
      } else {
        const status = await invoke<string>("query_vdd_service");
        setServiceStatus(status);
        toast("Service status refreshed.", "success");
      }
    } catch (err) {
      toast("Unable to run service action.", "error");
      console.error(err);
    }
  };

  const handleDriverToggle = async (key: ToggleKey, enabled: boolean) => {
    try {
      const optionMap: Record<string, string> = {
        logging: "logging",
        debug: "debug",
        hdrPlus: "hdr_plus",
        sdr10: "sdr10",
        customEdid: "custom_edid",
        preventSpoof: "prevent_spoof",
        ceaOverride: "cea_override",
        hardwareCursor: "hardware_cursor",
      };
      await invoke("driver_pipe_set_toggle", { option: optionMap[key], enabled });
      setDriverToggles((prev) => ({ ...prev, [key]: enabled }));
      toast("Driver option updated.", "success");
    } catch (err) {
      toast("Unable to update driver option.", "error");
      console.error(err);
    }
  };

  const handleDriverSetGpu = async (event: React.FormEvent) => {
    event.preventDefault();
    try {
      await invoke("driver_pipe_set_gpu", { name: driverGpuName });
      toast("Driver GPU set.", "success");
    } catch (err) {
      toast("Unable to set driver GPU.", "error");
      console.error(err);
    }
  };

  const header = (
    <PageHeader
      eyebrow="Driver"
      title="Virtual display driver"
      lede="Install, enable and inspect the driver that gives Windows an extra display to stream."
    />
  );

  if (platform !== "windows") {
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

  return (
    <>
      {header}
      <div className="grid">
        <Card
          className="span-7 wide-6"
          title="Driver manager"
          subtitle="Windows only. Installing needs administrator rights once."
          busy={loading}
        >
          <div className="status-row">
            <Status tone={driverStatus?.installed ? "ok" : "idle"}>
              {driverStatus?.installed ? "Driver installed" : "Driver not installed"}
            </Status>
            <Status tone={driverPing ? "ok" : driverPing === false ? "warn" : "idle"}>
              {driverPing ? "Pipe online" : driverPing === false ? "Pipe offline" : "Pipe not checked"}
            </Status>
          </div>
          <Metrics>
            <Metric label="Installed">{driverStatus?.installed ? "Yes" : "No"}</Metric>
            <Metric label="Status">{driverStatus?.status ?? "Unknown"}</Metric>
            <Metric label="Device">{driverStatus?.details?.friendlyName ?? "—"}</Metric>
            <Metric label="Pipe">{driverPing ? "Online" : "Offline"}</Metric>
          </Metrics>
          {driverPing === false && <p className="note">Service not running. Install and start the VDD service.</p>}
          <div className="actions">
            <button className="button" type="button" onClick={() => handleDriverAction("install")}>
              Install
            </button>
            <button className="button" type="button" onClick={() => handleDriverAction("enable")}>
              Enable
            </button>
            <button className="button" type="button" onClick={() => handleDriverAction("disable")}>
              Disable
            </button>
            <button className="button quiet" type="button" onClick={() => handleDriverAction("status")}>
              Refresh
            </button>
          </div>
          <hr className="rule" />
          <h3>Service</h3>
          <div className="actions">
            <button className="button" type="button" onClick={() => handleServiceAction("install")}>
              Install service
            </button>
            <button className="button" type="button" onClick={() => handleServiceAction("start")}>
              Start service
            </button>
            <button className="button" type="button" onClick={() => handleServiceAction("stop")}>
              Stop service
            </button>
            <button className="button quiet" type="button" onClick={() => handleServiceAction("query")}>
              Service status
            </button>
          </div>
          {serviceStatus && <p className="note mono">Service: {serviceStatus}</p>}
          {driverSettingsRaw && <p className="note mono">Pipe: {driverSettingsRaw}</p>}
        </Card>

        <Card className="span-5 wide-6" title="Driver options" subtitle="HDR, logging and driver flags, sent over the pipe">
          <div className="checks">
            {TOGGLES.map(([key, label]) => (
              <Check
                key={key}
                label={label}
                checked={driverToggles[key]}
                onChange={(checked) => handleDriverToggle(key, checked)}
              />
            ))}
          </div>
          <hr className="rule" />
          <form className="stack" onSubmit={handleDriverSetGpu}>
            <Field label="GPU name" hint="Exact adapter name from Windows display settings.">
              <input
                className="input"
                value={driverGpuName}
                onChange={(event) => setDriverGpuName(event.target.value)}
                placeholder="NVIDIA GeForce"
              />
            </Field>
            <div className="actions">
              <button className="button" type="submit">
                Apply GPU
              </button>
            </div>
          </form>
        </Card>

        <UsbDriverCard backend={backend === "online"} />
      </div>
    </>
  );
}
