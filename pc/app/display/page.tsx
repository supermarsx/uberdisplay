"use client";

// Display & codec: stream defaults, which display a session captures, and virtual displays.

import Link from "next/link";
import { useCallback, useEffect, useRef, useState } from "react";
import { DisabledReason, InlineError, useLoadable } from "../components/Failure";
import { ActionIcon } from "../components/ActionIcons";
import { InputModeSelect } from "../components/InputModeSelect";
import { Notice } from "../components/Notice";
import { useToast } from "../components/Toast";
import { Card, Check, EmptyState, Field, Loading, NumberField, PageHeader, Select } from "../components/ui";
import { SCALING_OPTIONS } from "../components/DeviceSettings";
import { useHost } from "../lib/host";
import { invoke } from "../lib/tauri";
import { SCALING_HELP, type DisplayInfo, type DriverReadiness, type HostSettings } from "../lib/types";

/** A failure of one action, kept in its card until it is retried or dismissed. */
type Failed = { what: string; error: unknown; retry: () => void };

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

  // ---- Failures stay in the card they happened in ----
  const [busy, setBusy] = useState<string | null>(null);
  const running = useRef(false);
  const [defaultsFailed, setDefaultsFailed] = useState<Failed | null>(null);
  const [targetFailed, setTargetFailed] = useState<Failed | null>(null);
  const [virtualFailed, setVirtualFailed] = useState<Failed | null>(null);
  const [listError, setListError] = useState<unknown>(null);
  const [virtualListError, setVirtualListError] = useState<unknown>(null);

  // Whether the virtual display driver can be used, asked before anything is pressed.
  const readiness = useLoadable<DriverReadiness>("driver_readiness", undefined, { enabled: platform === "windows", intervalMs: 8000 });
  const reloadReadiness = readiness.reload;

  const loadDisplays = useCallback(async () => {
    try {
      const data = await invoke<DisplayInfo[]>("list_displays");
      setDisplays(data ?? []);
      setListError(null);
    } catch (err) {
      // The last list stays; the card says it could not be refreshed.
      setListError(err);
    }
  }, []);

  const loadVirtualDisplays = useCallback(async () => {
    try {
      const data = await invoke<DisplayInfo[]>("list_virtual_displays");
      const count = await invoke<number>("virtual_display_count");
      setVirtualDisplays(data ?? []);
      setVirtualDisplayCount(Math.max(1, count || 1));
      setVirtualListError(null);
    } catch (err) {
      setVirtualListError(err);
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

  /** Runs one action at a time; a failure is kept for its card with a way to try again. */
  const act = async (
    name: string,
    what: string,
    setFailed: (failed: Failed | null) => void,
    work: () => Promise<void>,
    done: string | null
  ): Promise<boolean> => {
    if (running.current) {
      return false;
    }
    running.current = true;
    setBusy(name);
    setFailed(null);
    try {
      await work();
      if (done) {
        toast(done, "success");
      }
      return true;
    } catch (error) {
      setFailed({ what, error, retry: () => void act(name, what, setFailed, work, done) });
      return false;
    } finally {
      running.current = false;
      setBusy(null);
    }
  };

  const handleSave = (event?: React.FormEvent) => {
    event?.preventDefault();
    void act(
      "save",
      "Saving the stream defaults",
      setDefaultsFailed,
      async () => {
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
      },
      "Stream defaults saved."
    );
  };

  const handleReset = () =>
    void act(
      "reset",
      "Resetting the stream defaults",
      setDefaultsFailed,
      async () => {
        const saved = await invoke<HostSettings>("reset_settings");
        setForm(saved);
        setDirty(false);
        refreshStatus();
      },
      "Stream defaults reset."
    );

  const handleDisplayTargetSave = () =>
    void act(
      "target",
      "Setting the display a session captures",
      setTargetFailed,
      () => invoke("set_session_display_target", { displayId: displayTarget === "auto" ? null : displayTarget }),
      "Display target updated."
    );

  /** After a change to the virtual displays: the lists and the driver state are read again. */
  const afterVirtualChange = async () => {
    await Promise.all([loadVirtualDisplays(), loadDisplays()]);
    reloadReadiness();
  };

  const handleCreateVirtualDisplay = async () => {
    const before = virtualDisplays.length;
    const asked = await act(
      "create",
      "Creating a virtual display",
      setVirtualFailed,
      () => invoke("create_virtual_display", { label: virtualDisplayLabel }),
      null
    );
    await afterVirtualChange();
    if (asked) {
      toast(`The driver was asked for ${before + 1} virtual display${before + 1 === 1 ? "" : "s"}. It appears in the list when Windows has attached it.`, "success");
    }
  };

  const handleRemoveVirtualDisplay = async (displayId: string) => {
    await act(
      `remove-${displayId}`,
      `Removing the virtual display ${displayId.replace(/^\\\\\.\\/, "")}`,
      setVirtualFailed,
      () => invoke("remove_virtual_display", { displayId }),
      "The driver was asked to remove a virtual display."
    );
    await afterVirtualChange();
  };

  const handleSetVirtualDisplayCount = async () => {
    await act(
      "count",
      `Setting the number of virtual displays to ${virtualDisplayCount}`,
      setVirtualFailed,
      () => invoke("set_virtual_display_count", { count: virtualDisplayCount }),
      `The driver was asked for ${virtualDisplayCount} virtual display${virtualDisplayCount === 1 ? "" : "s"}.`
    );
    await afterVirtualChange();
  };

  const handleLinuxConfigApply = () =>
    void act(
      "linux",
      "Applying the Linux virtual display settings",
      setVirtualFailed,
      () =>
        invoke("set_linux_vdd_config", {
          baseDisplay: linuxConfig.baseDisplay,
          width: linuxConfig.width,
          height: linuxConfig.height,
          depth: linuxConfig.depth,
        }),
      "Linux virtual display settings applied."
    );

  const ready = readiness.value;
  // Why a virtual display cannot be created or changed now (Windows: the driver must answer).
  const virtualBlocked = platform === "windows" ? (ready ? ready.displayBlocked : readiness.error ? null : "Checking the virtual display driver.") : null;
  const virtualBlockedShort = virtualBlocked ? "The virtual display driver is not installed or not running." : null;

  const displaysSupported = platform === "windows" || platform === "linux";

  return (
    <>
      <PageHeader
        eyebrow="Display & codec"
        title="Stream and display settings"
        lede="Codec and quality defaults for all devices, and the display a session captures. A device can override any of them in its own settings on the Devices view."
      >
        <button className="button" type="button" disabled={busy !== null} onClick={handleReset}>
          {busy === "reset" ? "Resetting" : "Reset defaults"}
        </button>
        <DisabledReason reason={dirty ? null : "Nothing was changed."}>
          <button className="button primary" type="submit" form="stream-defaults" disabled={busy !== null || !dirty}>
            {busy === "save" ? "Saving" : "Save changes"}
          </button>
        </DisabledReason>
      </PageHeader>

      <div className="grid">
        <Card
          className="span-12 wide-6"
          title="Stream defaults"
          subtitle={dirty ? "Unsaved changes" : "Applied when a session starts; negotiation can override the codec"}
        >
          {defaultsFailed && (
            <InlineError what={`${defaultsFailed.what} did not work.`} error={defaultsFailed.error} onRetry={defaultsFailed.retry} retryLabel="Try again" retrying={busy !== null} onDismiss={() => setDefaultsFailed(null)} />
          )}
          <form id="stream-defaults" className="form-grid" onSubmit={handleSave}>
            <Field
              label="Video encoder (codec)"
              hint="Automatic uses the best codec both this PC and the device support. A chosen codec is used when both support it, else the best one they share."
            >
              <Select
                value={form.codec}
                onChange={(codec) => edit({ codec })}
                options={[
                  { value: "Automatic", label: "Automatic (best available)", description: "The best codec both this PC and the device support." },
                  ...codecOptions.map((codec) => ({ value: codec, label: codec })),
                ]}
              />
            </Field>
            <Field label="Quality (10 to 100)" hint="Higher quality uses more bitrate.">
              <NumberField value={form.quality} min={10} max={100} onCommit={(quality) => quality !== null && edit({ quality })} />
            </Field>
            <Field
              label="Frame rate limit (fps)"
              hint="The default for every device, 1 to 480. Each device's reported maximum, the captured display and the encoder can lower it. A device can have its own value."
            >
              <NumberField value={form.refreshCapHz} min={1} max={480} onCommit={(refreshCapHz) => refreshCapHz !== null && edit({ refreshCapHz })} />
            </Field>
            <Field label="Keyframe interval (frames)" hint="Shorter intervals recover faster after loss.">
              <NumberField value={form.keyframeInterval} min={15} max={300} onCommit={(keyframeInterval) => keyframeInterval !== null && edit({ keyframeInterval })} />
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
            <Field label="Input mode" hint="The kinds of input devices are used for. A device can choose its own on its settings page.">
              <InputModeSelect value={form.inputMode} onChange={(inputMode) => edit({ inputMode })} />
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
            {listError !== null && (
              <InlineError what="The displays of this PC could not be listed." error={listError} onRetry={() => void loadDisplays()} stale={displays.length > 0} />
            )}
            {targetFailed && (
              <InlineError what={`${targetFailed.what} did not work.`} error={targetFailed.error} onRetry={targetFailed.retry} retryLabel="Try again" retrying={busy !== null} onDismiss={() => setTargetFailed(null)} />
            )}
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
              <button className="button" type="button" disabled={busy !== null} onClick={handleDisplayTargetSave}>
                {busy === "target" ? "Applying" : "Apply"}
              </button>
            </div>
          </Card>
        )}

        {displaysSupported && (
          <Card className="span-7 wide-6" title="Virtual displays" subtitle="Create or remove virtual outputs">
            {platform === "windows" && ready && (
              <Notice
                id="display.driver"
                stateKey={ready.displayBlocked ? "blocked" : "ok"}
                tone={ready.displayBlocked ? "warning" : "ok"}
                title={ready.displayBlocked ? "Virtual display driver: not installed or not running" : "Virtual display driver: running"}
                actions={
                  ready.displayBlocked ? (
                    <Link className="button small" href="/driver">
                      Open Driver view
                    </Link>
                  ) : undefined
                }
              >
                {ready.displayBlocked ?? "Virtual displays can be created and removed."}
              </Notice>
            )}
            {platform === "windows" && readiness.error !== null && (
              <InlineError what="The state of the virtual display driver could not be read." error={readiness.error} onRetry={reloadReadiness} severity="warning" />
            )}
            {virtualListError !== null && (
              <InlineError what="The virtual displays could not be listed." error={virtualListError} onRetry={() => void loadVirtualDisplays()} stale={virtualDisplays.length > 0} />
            )}
            {virtualFailed && (
              <InlineError what={`${virtualFailed.what} did not work.`} error={virtualFailed.error} onRetry={virtualFailed.retry} retryLabel="Try again" retrying={busy !== null} onDismiss={() => setVirtualFailed(null)} />
            )}
            <div className="form-grid">
              <Field label="Label" hint="Used when requesting new outputs.">
                <input
                  className="input"
                  value={virtualDisplayLabel}
                  onChange={(event) => setVirtualDisplayLabel(event.target.value)}
                />
              </Field>
              <Field label="Display count" hint="Windows uses SETDISPLAYCOUNT, Linux starts Xvfb.">
                <NumberField value={virtualDisplayCount} min={1} max={12} disabled={virtualBlocked !== null} onCommit={(count) => count !== null && setVirtualDisplayCount(count)} />
              </Field>
            </div>
            <div className="actions">
              <DisabledReason reason={virtualBlockedShort}>
                <button className="button" type="button" disabled={busy !== null || virtualBlocked !== null} onClick={handleCreateVirtualDisplay}>
                  <ActionIcon action="displayAdd" />
                  {busy === "create" ? "Creating" : "Create virtual display"}
                </button>
              </DisabledReason>
              <DisabledReason reason={virtualBlockedShort}>
                <button className="button" type="button" disabled={busy !== null || virtualBlocked !== null} onClick={handleSetVirtualDisplayCount}>
                  <ActionIcon action="configure" />
                  {busy === "count" ? "Applying" : "Apply count"}
                </button>
              </DisabledReason>
            </div>
            {displaysLoading ? (
              <Loading>Loading virtual displays</Loading>
            ) : virtualDisplays.length === 0 ? (
              <EmptyState title="No virtual displays detected">
                {virtualBlocked
                  ? "The virtual display driver is not installed or not running. A real display or the test pattern can be streamed without it."
                  : "The driver is running. Create a display above."}
              </EmptyState>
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
                    <DisabledReason reason={virtualBlockedShort}>
                      <button
                        className="button small quiet danger"
                        type="button"
                        disabled={busy !== null || virtualBlocked !== null}
                        onClick={() => handleRemoveVirtualDisplay(display.id)}
                      >
                        <ActionIcon action="displayRemove" />
                        {busy === `remove-${display.id}` ? "Removing" : "Remove"}
                      </button>
                    </DisabledReason>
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
                <NumberField value={linuxConfig.baseDisplay} min={1} max={999} onCommit={(next) => next !== null && setLinuxConfig({ ...linuxConfig, baseDisplay: next })} />
              </Field>
              <Field label="Width">
                <NumberField value={linuxConfig.width} min={320} max={16384} onCommit={(next) => next !== null && setLinuxConfig({ ...linuxConfig, width: next })} />
              </Field>
              <Field label="Height">
                <NumberField value={linuxConfig.height} min={240} max={16384} onCommit={(next) => next !== null && setLinuxConfig({ ...linuxConfig, height: next })} />
              </Field>
              <Field label="Depth">
                <NumberField value={linuxConfig.depth} min={16} max={32} onCommit={(depth) => depth !== null && setLinuxConfig({ ...linuxConfig, depth })} />
              </Field>
            </div>
            <div className="actions">
              <button className="button" type="button" disabled={busy !== null} onClick={handleLinuxConfigApply}>
                {busy === "linux" ? "Applying" : "Apply Linux config"}
              </button>
            </div>
            <p className="note">Linux only. Applying restarts any running Xvfb instances.</p>
          </Card>
        )}
      </div>
    </>
  );
}
