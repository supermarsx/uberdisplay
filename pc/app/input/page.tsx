"use client";

// Input: the defaults for remote input and the pen, one device's own settings over them,
// and what is being injected right now.

import { useEffect, useState } from "react";
import { InputSettingsEditor } from "../components/DeviceSettings";
import { useToast } from "../components/Toast";
import { Card, Metric, Metrics, PageHeader, Select, Status } from "../components/ui";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import { fallbackInputSettings, type DeviceView, type InputOverrides, type InputSettings } from "../lib/types";

export default function InputPage() {
  const { inputStatus, backend, devices, setDevices } = useHost();
  const toast = useToast();
  // Until the saved defaults are loaded the switches show the built-in defaults: nothing is
  // injected.
  const [defaults, setDefaults] = useState<InputSettings>(fallbackInputSettings);
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // "" edits the defaults; a device id edits that device's own settings.
  const [target, setTarget] = useState("");

  const load = async () => {
    try {
      const data = await invoke<InputSettings>("get_input_settings");
      if (data) {
        setDefaults({ ...fallbackInputSettings, ...data });
        setLoaded(true);
        setLoadError(null);
      }
    } catch (err) {
      setLoadError(describeError(err, "The saved input settings could not be read."));
    }
  };

  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const saved = (devices ?? []).filter((device: DeviceView) => !device.discovered);
  const device = saved.find((candidate) => candidate.id === target) ?? null;

  /** Saves changed defaults. The switches keep their previous value when the save fails. */
  const saveDefaults = async (changes: Partial<InputSettings>) => {
    if (busy) {
      return;
    }
    const previous = defaults;
    setDefaults({ ...defaults, ...changes });
    setBusy(true);
    try {
      const result = await invoke<InputSettings>("set_input_settings", { settings: changes });
      if (result) {
        setDefaults({ ...fallbackInputSettings, ...result });
      }
    } catch (err) {
      setDefaults(previous);
      toast(describeError(err, "The input settings were not saved. The previous values are still in effect."), "error", { error: err, what: "The input settings were not saved. The previous values are still in effect." });
    } finally {
      setBusy(false);
    }
  };

  const saveDevice = async (overrides: InputOverrides) => {
    if (!device || busy) {
      return;
    }
    setBusy(true);
    try {
      const list = await invoke<DeviceView[]>("set_device_input_overrides", { deviceId: device.id, overrides });
      setDevices(list ?? []);
    } catch (err) {
      toast(describeError(err, `The input settings of ${device.name} were not saved.`), "error", { error: err, what: `The input settings of ${device.name} were not saved.` });
    } finally {
      setBusy(false);
    }
  };

  const values = device ? device.inputSettings ?? defaults : defaults;
  const editor = (part: "input" | "pen") =>
    device ? (
      <InputSettingsEditor
        part={part}
        values={values}
        defaults={defaults}
        overrides={device.inputOverrides ?? {}}
        busy={busy}
        onChange={saveDevice}
      />
    ) : (
      <InputSettingsEditor part={part} values={values} busy={busy || !loaded} onDefaultsChange={saveDefaults} />
    );
  const overrideCount = device
    ? Object.values(device.inputOverrides ?? {}).filter((value) => value !== null && value !== undefined).length
    : 0;

  const injecting = inputStatus?.effective.enableInput
    ? [
        inputStatus.effective.keyboard ? "keyboard" : null,
        inputStatus.effective.touch ? "touch" : null,
        inputStatus.effective.pen ? "pen" : null,
      ].filter(Boolean)
    : [];
  const blocked = Boolean(inputStatus?.keyboardError || inputStatus?.pointerError);

  return (
    <>
      <PageHeader
        eyebrow="Input"
        title="Remote input"
        lede="What connected devices may control on this PC. Keyboard, touch and pen are off until they are turned on."
      />

      <div className="grid">
        <Card
          className="span-12"
          title="Settings to edit"
          subtitle="The defaults apply to every device. A device can have its own value for any setting."
        >
          <label className="setting-row">
            <span>Edit</span>
            <Select
              value={device ? device.id : ""}
              onChange={setTarget}
              options={[
                { value: "", label: "Defaults for all devices" },
                ...saved.map((candidate) => ({ value: candidate.id, label: candidate.name, group: "One device" })),
              ]}
            />
          </label>
          <p className="note">
            {device
              ? `${device.name} has ${overrideCount === 0 ? "no settings of its own and follows the defaults" : `${overrideCount} setting${overrideCount === 1 ? "" : "s"} of its own`}. A setting with its own value has a Reset to default control.`
              : "Changes are saved on this PC and apply at once to every device that has no value of its own for the setting. Switching an input off releases the keys or pointers it still holds."}
          </p>
          {loadError && (
            <p className="note error">
              {loadError}{" "}
              <button className="button small quiet" type="button" onClick={load}>
                Retry
              </button>
            </p>
          )}
        </Card>

        <Card
          className="span-6"
          title="Remote input (keyboard, touch, mouse)"
          subtitle={device ? `Settings of ${device.name}` : "Defaults for all devices"}
          busy={backend === "loading"}
        >
          {editor("input")}
        </Card>

        <Card
          className="span-6"
          title="Pen"
          subtitle={device ? `Settings of ${device.name}` : "Defaults for all devices"}
          busy={backend === "loading"}
        >
          {editor("pen")}
        </Card>

        <Card className="span-12" title="Injecting now" subtitle="For the active device, by its effective settings">
          {inputStatus ? (
            <>
              <div className="status-row">
                <Status tone={inputStatus.connected ? "ok" : "idle"}>
                  {inputStatus.connected ? "Connected" : "Not connected"}
                </Status>
                <Status tone={blocked ? "danger" : injecting.length > 0 ? "ok" : "idle"}>
                  {blocked ? "Input blocked" : `Injecting: ${injecting.join(", ") || "nothing"}`}
                </Status>
              </div>
              <Metrics>
                <Metric label="Key events">{inputStatus.keysInjected}</Metric>
                <Metric label="Pointer frames">{inputStatus.pointerFrames}</Metric>
              </Metrics>
              {inputStatus.keyboardError && (
                <p className="note error">Keyboard injection failed: {inputStatus.keyboardError}</p>
              )}
              {inputStatus.pointerError && (
                <p className="note error">Touch/pen injection failed: {inputStatus.pointerError}</p>
              )}
            </>
          ) : (
            <p className="note">Input status is not available: the host backend did not answer.</p>
          )}
        </Card>
      </div>
    </>
  );
}
