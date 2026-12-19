"use client";

// Display & codec: stream defaults, which display a session captures, and virtual displays.

import { useCallback, useEffect, useState } from "react";
import { useToast } from "../components/Toast";
import { Card, Check, EmptyState, Field, Loading, PageHeader, Select } from "../components/ui";
import { SCALING_OPTIONS } from "../components/DeviceSettings";
import { useHost } from "../lib/host";
import { invoke } from "../lib/tauri";
import { SCALING_HELP, type DisplayInfo, type HostSettings } from "../lib/types";

const codecOptions = [
  "H.264 High",
  "H.265 HEVC",
  "H.266",
  "AV1",
  "VP9",
  "EVC (xevd/xeve)",
  "MPEG-5 LCEVC",
];

export default function DisplayPage() {
  const { status, platform, backend, refreshStatus } = useHost();
  const toast = useToast();
  const [form, setForm] = useState<HostSettings>(status.settings);
  const [dirty, setDirty] = useState(false);
  const [displays, setDisplays] = useState<DisplayInfo[]>([]);
  const [virtualDisplays, setVirtualDisplays] = useState<DisplayInfo[]>([]);
  const [displaysLoading, setDisplaysLoading] = useState(true);
  const [displayTarget, setDisplayTarget] = useState("auto");
  const [virtualDisplayLabel, setVirtualDisplayLabel] = useState("UberDisplay");
  const [virtualDisplayCount, setVirtualDisplayCount] = useState(1);
  const [linuxConfig, setLinuxConfig] = useState({
    baseDisplay: 99,
    width: 2560,
    height: 1600,
    depth: 24,
  });

  // Follow the saved settings until the user starts editing.
  useEffect(() => {
    if (!dirty) {
      setForm(status.settings);
    }
  }, [status.settings, dirty]);

  const edit = (patch: Partial<HostSettings>) => {
    setForm((prev) => ({ ...prev, ...patch }));
    setDirty(true);
  };

  const loadDisplays = useCallback(async () => {
    try {
      const data = await invoke<DisplayInfo[]>("list_displays");
      setDisplays(data ?? []);
    } catch (_error) {
      setDisplays([]);
    }
  }, []);

  const loadVirtualDisplays = useCallback(async () => {
    try {
      const data = await invoke<DisplayInfo[]>("list_virtual_displays");
      const count = await invoke<number>("virtual_display_count");
      setVirtualDisplays(data ?? []);
      setVirtualDisplayCount(Math.max(1, count || 1));
    } catch (_error) {
      setVirtualDisplays([]);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    Promise.all([loadDisplays(), loadVirtualDisplays()]).finally(() => {
      if (!cancelled) {
        setDisplaysLoading(false);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [loadDisplays, loadVirtualDisplays]);

  const handleSave = async (event?: React.FormEvent) => {
    event?.preventDefault();
    try {
      const payload = {
        codec: form.codec,
        quality: Number(form.quality),
        refreshCapHz: Number(form.refreshCapHz),
        keyframeInterval: Number(form.keyframeInterval),
        inputMode: form.inputMode,
        scalingMode: form.scalingMode ?? "fit",
        allowUpscale: form.allowUpscale ?? false,
      };
      const saved = await invoke<HostSettings>("update_settings", { settings: payload });
      setForm(saved);
      setDirty(false);
      refreshStatus();
      toast("Stream defaults saved.", "success");
    } catch (err) {
      toast("Unable to save stream defaults.", "error");
      console.error(err);
    }
  };

  const handleReset = async () => {
    try {
      const saved = await invoke<HostSettings>("reset_settings");
      setForm(saved);
      setDirty(false);
      refreshStatus();
      toast("Stream defaults reset.", "success");
    } catch (err) {
      toast("Unable to reset stream defaults.", "error");
      console.error(err);
    }
  };

  const handleDisplayTargetSave = async () => {
    try {
      const payload = displayTarget === "auto" ? null : displayTarget;
      await invoke("set_session_display_target", { displayId: payload });
      toast("Display target updated.", "success");
    } catch (err) {
      toast("Unable to update display target.", "error");
      console.error(err);
    }
  };

  const handleCreateVirtualDisplay = async () => {
    try {
      await invoke("create_virtual_display", { label: virtualDisplayLabel });
      toast("Virtual display creation requested.", "success");
      loadVirtualDisplays();
      loadDisplays();
    } catch (err) {
      toast("Unable to create virtual display.", "error");
      console.error(err);
    }
  };

  const handleRemoveVirtualDisplay = async (displayId: string) => {
    try {
      await invoke("remove_virtual_display", { displayId });
      toast("Virtual display removal requested.", "success");
      loadVirtualDisplays();
      loadDisplays();
    } catch (err) {
      toast("Unable to remove virtual display.", "error");
      console.error(err);
    }
  };

  const handleSetVirtualDisplayCount = async () => {
    try {
      await invoke("set_virtual_display_count", { count: virtualDisplayCount });
      toast(`Virtual display count set to ${virtualDisplayCount}.`, "success");
      loadVirtualDisplays();
      loadDisplays();
    } catch (err) {
      toast("Unable to update virtual display count.", "error");
      console.error(err);
    }
  };

  const handleLinuxConfigApply = async () => {
    try {
      await invoke("set_linux_vdd_config", {
        baseDisplay: linuxConfig.baseDisplay,
        width: linuxConfig.width,
        height: linuxConfig.height,
        depth: linuxConfig.depth,
      });
      toast("Linux VDD config applied.", "success");
    } catch (err) {
      toast("Unable to apply Linux VDD config.", "error");
      console.error(err);
    }
  };

  const displaysSupported = platform === "windows" || platform === "linux";

  return (
    <>
      <PageHeader
        eyebrow="Display & codec"
        title="Stream and display settings"
        lede="Codec and quality defaults for all devices, and the display a session captures. A device can override any of them in its own settings on the Devices view."
      >
        <button className="button" type="button" onClick={handleReset}>
          Reset defaults
        </button>
        <button className="button primary" type="submit" form="stream-defaults">
          Save changes
        </button>
      </PageHeader>

      <div className="grid">
        <Card
          className="span-12 wide-6"
          title="Stream defaults"
          subtitle={dirty ? "Unsaved changes" : "Applied when a session starts; negotiation can override the codec"}
        >
          <form id="stream-defaults" className="form-grid" onSubmit={handleSave}>
            <Field
              label="Video encoder (codec)"
              hint="The codec the host prefers. If the device or this PC does not support it, the best codec both support is used."
            >
              <Select
                value={form.codec}
                onChange={(codec) => edit({ codec })}
                options={codecOptions.map((codec) => ({ value: codec, label: codec }))}
              />
            </Field>
            <Field label="Quality (10 to 100)" hint="Higher quality uses more bitrate.">
              <input
                className="input"
                type="number"
                min={10}
                max={100}
                value={form.quality}
                onChange={(event) => edit({ quality: Number(event.target.value) })}
              />
            </Field>
            <Field
              label="Frame rate limit (fps)"
              hint="The default for every device, 1 to 480. Each device's reported maximum, the captured display and the encoder can lower it. A device can have its own value."
            >
              <input
                className="input"
                type="number"
                min={1}
                max={480}
                value={form.refreshCapHz}
                onChange={(event) => edit({ refreshCapHz: Number(event.target.value) })}
              />
            </Field>
            <Field label="Keyframe interval (frames)" hint="Shorter intervals recover faster after loss.">
              <input
                className="input"
                type="number"
                min={15}
                max={300}
                value={form.keyframeInterval}
                onChange={(event) => edit({ keyframeInterval: Number(event.target.value) })}
              />
            </Field>
            <Field label="Scaling" hint={SCALING_HELP[form.scalingMode ?? "fit"]}>
              <Select
                value={form.scalingMode ?? "fit"}
                onChange={(scalingMode) => edit({ scalingMode })}
                options={SCALING_OPTIONS}
              />
            </Field>
            <Check
              checked={form.allowUpscale ?? false}
              onChange={(allowUpscale) => edit({ allowUpscale })}
              label="Allow upscaling on this PC"
            />
            <p className="note">
              Off: a display smaller than the device's screen is sent at its own size and the device enlarges it. On: this PC enlarges
              it, which costs bitrate and encoder time.
            </p>
            <Field label="Input mode" hint="Shown on the host and sent to clients.">
              <input className="input" value={form.inputMode} onChange={(event) => edit({ inputMode: event.target.value })} />
            </Field>
          </form>
        </Card>

        {!displaysSupported && backend !== "loading" && (
          <div className="span-12 wide-6">
            <EmptyState title="Display targets are not available here">
              Choosing a capture display and creating virtual displays is supported on Windows and Linux hosts.
              {platform !== "unknown" ? ` This host reports ${platform}.` : " This window has no host backend."}
            </EmptyState>
          </div>
        )}

        {displaysSupported && (
          <Card className="span-5 wide-6" title="Display target" subtitle="Assign sessions to a display output">
            <div className="form-grid">
              <Field label="Target display" wide>
                <Select
                  value={displayTarget}
                  onChange={setDisplayTarget}
                  options={[
                    { value: "auto", label: "Auto (primary display)" },
                    ...displays.map((display) => ({
                      value: display.id,
                      label: `${display.name || display.id} (${display.width} × ${display.height} at ${display.refreshHz} Hz)`,
                    })),
                  ]}
                />
              </Field>
            </div>
            <div className="actions">
              <button className="button" type="button" onClick={handleDisplayTargetSave}>
                Apply
              </button>
            </div>
          </Card>
        )}

        {displaysSupported && (
          <Card className="span-7 wide-6" title="Virtual displays" subtitle="Create or remove virtual outputs">
            <div className="form-grid">
              <Field label="Label" hint="Used when requesting new outputs.">
                <input
                  className="input"
                  value={virtualDisplayLabel}
                  onChange={(event) => setVirtualDisplayLabel(event.target.value)}
                />
              </Field>
              <Field label="Display count" hint="Windows uses SETDISPLAYCOUNT, Linux starts Xvfb.">
                <input
                  className="input"
                  type="number"
                  min={1}
                  max={12}
                  value={virtualDisplayCount}
                  onChange={(event) => setVirtualDisplayCount(Number(event.target.value))}
                />
              </Field>
            </div>
            <div className="actions">
              <button className="button" type="button" onClick={handleCreateVirtualDisplay}>
                Create
              </button>
              <button className="button" type="button" onClick={handleSetVirtualDisplayCount}>
                Apply count
              </button>
            </div>
            {displaysLoading ? (
              <Loading>Loading virtual displays</Loading>
            ) : virtualDisplays.length === 0 ? (
              <EmptyState title="No virtual displays detected">Install the driver and create a display.</EmptyState>
            ) : (
              <ul className="rows">
                {virtualDisplays.map((display) => (
                  <li key={display.id}>
                    <div className="row-main">
                      <span className="row-title">{display.name || display.id}</span>
                      <span className="row-meta">
                        {display.width} x {display.height} @ {display.refreshHz} Hz
                        {display.active ? " • Active" : ""}
                      </span>
                    </div>
                    <button
                      className="button small quiet danger"
                      type="button"
                      onClick={() => handleRemoveVirtualDisplay(display.id)}
                    >
                      Remove
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </Card>
        )}

        {platform === "linux" && (
          <Card className="span-12 wide-6" title="Linux virtual display" subtitle="Xvfb base display and resolution">
            <div className="form-grid">
              <Field label="Base display">
                <input
                  className="input"
                  type="number"
                  min={1}
                  value={linuxConfig.baseDisplay}
                  onChange={(event) => setLinuxConfig({ ...linuxConfig, baseDisplay: Number(event.target.value) })}
                />
              </Field>
              <Field label="Width">
                <input
                  className="input"
                  type="number"
                  min={320}
                  value={linuxConfig.width}
                  onChange={(event) => setLinuxConfig({ ...linuxConfig, width: Number(event.target.value) })}
                />
              </Field>
              <Field label="Height">
                <input
                  className="input"
                  type="number"
                  min={240}
                  value={linuxConfig.height}
                  onChange={(event) => setLinuxConfig({ ...linuxConfig, height: Number(event.target.value) })}
                />
              </Field>
              <Field label="Depth">
                <input
                  className="input"
                  type="number"
                  min={16}
                  max={32}
                  value={linuxConfig.depth}
                  onChange={(event) => setLinuxConfig({ ...linuxConfig, depth: Number(event.target.value) })}
                />
              </Field>
            </div>
            <div className="actions">
              <button className="button" type="button" onClick={handleLinuxConfigApply}>
                Apply Linux config
              </button>
            </div>
            <p className="note">Linux only. Applying restarts any running Xvfb instances.</p>
          </Card>
        )}
      </div>
    </>
  );
}
