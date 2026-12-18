"use client";

// Input: the host-wide switches for injecting what a connected device sends, and what is
// being injected right now.

import Link from "next/link";
import { useEffect, useState } from "react";
import { useToast } from "../components/Toast";
import { Card, Check, Metric, Metrics, PageHeader, Status } from "../components/ui";
import { useHost } from "../lib/host";
import { invoke } from "../lib/tauri";

type InputControls = {
  enableInput: boolean;
  captureOnConnect: boolean;
  touch: boolean;
  pen: boolean;
  keyboard: boolean;
};

export default function InputPage() {
  const { inputStatus, backend } = useHost();
  const toast = useToast();
  // Off until the saved host settings are loaded: nothing is injected by default.
  const [inputControls, setInputControls] = useState<InputControls>({
    enableInput: false,
    captureOnConnect: true,
    touch: false,
    pen: false,
    keyboard: false,
  });
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    let cancelled = false;
    const loadInputSettings = async () => {
      try {
        const data = await invoke<{
          enableInput: boolean;
          touch: boolean;
          pen: boolean;
          keyboard: boolean;
        }>("get_input_settings");
        if (!cancelled) {
          setInputControls((prev) => ({ ...prev, ...data }));
          setLoaded(true);
        }
      } catch (_error) {
        // Outside the host shell there is nothing to load.
      }
    };
    loadInputSettings();
    return () => {
      cancelled = true;
    };
  }, []);

  const handleInputToggle = async (label: string, enabled: boolean, nextPermissions: InputControls) => {
    const previous = inputControls;
    try {
      // Saved on the host and applied to the running session at once; turning an input off
      // releases the keys or pointers it still holds.
      await invoke("set_input_settings", {
        settings: {
          enableInput: nextPermissions.enableInput,
          touch: nextPermissions.touch,
          pen: nextPermissions.pen,
          keyboard: nextPermissions.keyboard,
        },
      });
      toast(`Remote input ${label} ${enabled ? "enabled" : "disabled"}.`, "success");
    } catch (err) {
      // Show what is really in effect.
      setInputControls(previous);
      toast("Unable to update remote input.", "error");
      console.error(err);
    }
  };

  const toggle = (key: keyof InputControls, label: string) => (next: boolean) => {
    const nextState = { ...inputControls, [key]: next };
    setInputControls(nextState);
    handleInputToggle(label, next, nextState);
  };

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
        lede="Choose what a connected device may control on this PC. Everything is off until you turn it on."
      />

      <div className="grid">
        <Card
          className="span-7 wide-6"
          title="Allow from the device"
          subtitle="Saved on this PC and applied to the running session immediately"
          busy={backend === "loading"}
        >
          <div className="stack">
            <Check label="Enable input" checked={inputControls.enableInput} onChange={toggle("enableInput", "master")} />
            <div className="checks">
              <Check label="Keyboard" checked={inputControls.keyboard} onChange={toggle("keyboard", "keyboard")} />
              <Check label="Touch" checked={inputControls.touch} onChange={toggle("touch", "touch")} />
              <Check label="Pen" checked={inputControls.pen} onChange={toggle("pen", "pen")} />
            </div>
            <Check
              label="Capture on connect"
              checked={inputControls.captureOnConnect}
              onChange={toggle("captureOnConnect", "auto-capture")}
            />
          </div>
          <p className="note">
            Off by default. Enable input is the master switch over keyboard, touch and pen. A paired device&apos;s own
            permissions, set on the <Link href="/">Devices</Link> view, can only narrow these.
          </p>
          {backend === "online" && !loaded && (
            <p className="note error">The saved switches could not be read from the host.</p>
          )}
        </Card>

        <Card className="span-5 wide-6" title="Injecting now" subtitle="After the active device's permissions">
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
