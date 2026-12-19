"use client";

// The first-run guide and the opening splash. Mounted once, in the app shell.
//
// The guide is shown once (a flag in this window's storage) and again from Settings
// (`openGuide()`). Every choice in it writes the same host setting as the Settings and Input
// views do; nothing is kept here.

import "./onboarding.css";
import { useEffect, useRef, useState } from "react";
import { GUIDE_DONE_KEY, onOpenGuide, openPairDialog } from "../lib/discovery";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import type { InputSettings, UsbSettings } from "../lib/types";
import { useNetworkSettings } from "./NetworkDevices";
import { useToast } from "./Toast";
import { Check, FieldGroup, Hourglass } from "./ui";

/** Covers the window with the hourglass until the host has answered for the first time. */
export function Splash() {
  const { backend } = useHost();
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (backend !== "loading") {
      setDone(true);
      return;
    }
    // Never in the way for long: a host that does not answer is reported by the shell itself.
    const timer = window.setTimeout(() => setDone(true), 4000);
    return () => window.clearTimeout(timer);
  }, [backend]);
  return (
    <div className={`splash${done ? " done" : ""}`} role="status" aria-hidden={done}>
      <Hourglass size={48} />
      <span>Starting UberDisplay</span>
    </div>
  );
}

const STEPS = ["What this app does", "How devices connect", "Remote input", "Pair a device", "Done"] as const;

export default function FirstRun() {
  const toast = useToast();
  const { backend, available } = useHost();
  const dialog = useRef<HTMLDialogElement>(null);
  const [open, setOpen] = useState(false);
  const [step, setStep] = useState(0);
  const network = useNetworkSettings();
  const [usb, setUsb] = useState<UsbSettings | null>(null);
  const [input, setInput] = useState<InputSettings | null>(null);
  const [busy, setBusy] = useState(false);

  // Shown once, when the host is there to take the choices.
  useEffect(() => {
    if (backend !== "online") {
      return;
    }
    try {
      if (!window.localStorage.getItem(GUIDE_DONE_KEY)) {
        setOpen(true);
      }
    } catch (_error) {
      // No storage: the guide stays available from Settings.
    }
  }, [backend]);

  useEffect(
    () =>
      onOpenGuide(() => {
        setStep(0);
        setOpen(true);
      }),
    []
  );

  useEffect(() => {
    const element = dialog.current;
    if (!element) {
      return;
    }
    if (open && !element.open) {
      element.showModal();
      invoke<UsbSettings>("get_usb_settings").then(setUsb).catch(() => setUsb(null));
      invoke<InputSettings>("get_input_settings").then(setInput).catch(() => setInput(null));
    } else if (!open && element.open) {
      element.close();
    }
  }, [open]);

  const finish = () => {
    try {
      window.localStorage.setItem(GUIDE_DONE_KEY, "1");
    } catch (_error) {
      // Without storage the guide shows again next time; nothing else depends on it.
    }
    setOpen(false);
    setStep(0);
  };

  const saveUsb = async (next: UsbSettings) => {
    const before = usb;
    setUsb(next);
    setBusy(true);
    try {
      setUsb(await invoke<UsbSettings>("set_usb_settings", { settings: next }));
    } catch (err) {
      setUsb(before);
      toast(describeError(err, "Unable to save the USB settings."), "error", { error: err, what: "Unable to save the USB settings." });
    } finally {
      setBusy(false);
    }
  };

  const saveInput = async (changes: Partial<InputSettings>) => {
    if (!input) {
      return;
    }
    const before = input;
    setInput({ ...input, ...changes });
    setBusy(true);
    try {
      setInput(await invoke<InputSettings>("set_input_settings", { settings: changes }));
    } catch (err) {
      setInput(before);
      toast(describeError(err, "Unable to save the input settings."), "error", { error: err, what: "Unable to save the input settings." });
    } finally {
      setBusy(false);
    }
  };

  const adb = available?.usb.adb.state;
  const last = step === STEPS.length - 1;

  return (
    <dialog className="sheet" ref={dialog} aria-labelledby="guide-title" onClose={() => open && finish()}>
      <form method="dialog" onSubmit={(event) => event.preventDefault()}>
        <div className="sheet-head">
          <h2 id="guide-title">{STEPS[step]}</h2>
          <p>
            Step {step + 1} of {STEPS.length}. Everything here can be changed later in Settings.
          </p>
        </div>
        <div className="sheet-body">
          {/* Keyed by step, so each one settles in like a view does. */}
          <div className="guide-step" key={step}>
            {step === 0 && (
              <>
                <p>
                  UberDisplay turns an Android device into an extra display for this PC. This app is the host: it adds
                  a display to Windows, sends its picture to the device, and can take keyboard, touch, pen and mouse
                  input back from it.
                </p>
                <p>
                  The device runs the UberDisplay app. It connects over a USB cable or over the local network. Several
                  devices can be saved and connected; the display streams to one of them at a time.
                </p>
              </>
            )}
            {step === 1 && (
              <>
                <FieldGroup
                  label="USB"
                  wide
                  hint={
                    adb === "ok"
                      ? "USB detection is on: a device that is plugged in, unlocked and has allowed USB debugging is listed under Available devices."
                      : adb === "missing"
                        ? "USB detection is off because adb was not found on this PC. The Devices view says what is missing."
                        : "A device that is plugged in, unlocked and has allowed USB debugging is listed under Available devices."
                  }
                >
                  <Check
                    label="Connect saved devices when they are plugged in"
                    checked={usb?.autoConnect ?? false}
                    disabled={!usb || busy}
                    onChange={(checked) => usb && saveUsb({ ...usb, autoConnect: checked })}
                  />
                </FieldGroup>
                <FieldGroup
                  label="Network"
                  wide
                  hint="Off by default. While it is on, this PC sends and listens for local-network announcements to find devices; while it is off, it does neither. The device has its own switch: Announce this device on the network."
                >
                  <Check
                    label="Find devices on the network automatically"
                    checked={network.settings?.enabled ?? false}
                    disabled={!network.settings || network.busy}
                    onChange={(checked) => network.settings && network.save({ ...network.settings, enabled: checked })}
                  />
                </FieldGroup>
                <p>A device can always be added by the address it shows, or paired with a QR code in a later step.</p>
              </>
            )}
            {step === 2 && (
              <>
                <p>
                  Remote input lets a connected device control this PC. Each kind is off until it is switched on here
                  or in the Input view, and each saved device can be given less.
                </p>
                <FieldGroup label="Input from devices" wide>
                  <Check
                    label="Keyboard: keys typed on the device are typed on this PC"
                    checked={!!input?.enableInput && !!input?.keyboard}
                    disabled={!input || busy}
                    onChange={(checked) => saveInput(checked ? { enableInput: true, keyboard: true } : { keyboard: false })}
                  />
                  <Check
                    label="Touch: fingers on the device screen act as touch on the display"
                    checked={!!input?.enableInput && !!input?.touch}
                    disabled={!input || busy}
                    onChange={(checked) => saveInput(checked ? { enableInput: true, touch: true } : { touch: false })}
                  />
                  <Check
                    label="Pen: a stylus draws with pressure and tilt"
                    checked={!!input?.enableInput && !!input?.pen}
                    disabled={!input || busy}
                    onChange={(checked) => saveInput(checked ? { enableInput: true, pen: true } : { pen: false })}
                  />
                  <Check
                    label="Mouse and touchpad: the device screen moves the pointer of this PC"
                    checked={!!input?.enableInput && !!input?.mouse}
                    disabled={!input || busy}
                    onChange={(checked) => saveInput(checked ? { enableInput: true, mouse: true } : { mouse: false })}
                  />
                </FieldGroup>
              </>
            )}
            {step === 3 && (
              <>
                <p>
                  Pairing adds a device without typing an address. This PC shows a QR code; the device scans it in
                  UberDisplay under Pair with a PC, is saved here and connects. Both must be on the same network.
                </p>
                <p>
                  <button
                    className="button primary"
                    type="button"
                    onClick={() => {
                      finish();
                      openPairDialog();
                    }}
                  >
                    Pair a device now
                  </button>
                </p>
                <p>Pairing is also on the Devices view, at any time. Opening it here ends this guide.</p>
              </>
            )}
            {step === 4 && (
              <>
                <p>
                  The Devices view lists what is detected and what is saved. Session starts and stops the stream.
                  Help explains each view.
                </p>
                <p>This guide can be shown again from Settings.</p>
              </>
            )}
          </div>
        </div>
        <div className="sheet-foot">
          <span className="guide-dots">
            {busy && <Hourglass size={16} />}
            {!last && (
              <button className="button small quiet" type="button" onClick={finish}>
                Skip the guide
              </button>
            )}
          </span>
          {step > 0 && (
            <button className="button" type="button" onClick={() => setStep(step - 1)}>
              Back
            </button>
          )}
          {last ? (
            <button className="button primary" type="button" onClick={finish}>
              Finish
            </button>
          ) : (
            <button className="button primary" type="button" onClick={() => setStep(step + 1)}>
              Next
            </button>
          )}
        </div>
      </form>
    </dialog>
  );
}
