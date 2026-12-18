"use client";

// The fields for reaching a device and asking for a stream: transport, address or USB
// device, resolution, encoder and the codecs the client accepts. Used by the manual
// connection on the Session view and by saved devices on the Devices view.

import { useCallback, useState } from "react";
import { describeError, invoke } from "../lib/tauri";
import type { ClientCodecs, ConnectParams, UsbDevice } from "../lib/types";
import { useToast } from "./Toast";
import { Check, Field, FieldGroup } from "./ui";

/** Android devices adb sees over USB (`usb_list_devices`). */
export function useUsbDevices() {
  const toast = useToast();
  const [usbDevices, setUsbDevices] = useState<UsbDevice[]>([]);
  const [usbError, setUsbError] = useState<string | null>(null);
  const [usbLoading, setUsbLoading] = useState(false);

  const refreshUsbDevices = useCallback(async () => {
    setUsbLoading(true);
    try {
      const list = await invoke<UsbDevice[]>("usb_list_devices");
      setUsbDevices(list ?? []);
      setUsbError(null);
      if ((list ?? []).length === 0) {
        toast("No Android device found over USB.", "info");
      }
    } catch (err) {
      setUsbDevices([]);
      const message = describeError(err, "Unable to list USB devices.");
      setUsbError(message);
      toast(message, "error");
    } finally {
      setUsbLoading(false);
    }
  }, [toast]);

  return { usbDevices, usbError, usbLoading, refreshUsbDevices, clearUsbError: () => setUsbError(null) };
}

const CODEC_LABELS: Array<[keyof ClientCodecs, string]> = [
  ["h265", "H.265"],
  ["av1", "AV1"],
  ["h264", "H.264"],
  ["vp9", "VP9"],
  ["evc", "EVC"],
  ["lcevc", "LCEVC"],
];

type Props = {
  value: ConnectParams;
  onChange: (next: ConnectParams) => void;
  usbDevices: UsbDevice[];
  onTransportChange?: (transport: ConnectParams["transport"]) => void;
  /** Which part to draw: where the device is, or what stream to ask for. */
  part: "endpoint" | "stream";
  /** Also ask for the device port of a USB device (saved devices; adb forwards to it). */
  usbPort?: boolean;
};

export default function ConnectionFields({ value, onChange, usbDevices, onTransportChange, part, usbPort }: Props) {
  const number = (key: "port" | "width" | "height" | "hostWidth" | "hostHeight" | "encoderId") =>
    (event: React.ChangeEvent<HTMLInputElement>) => onChange({ ...value, [key]: Number(event.target.value) });

  if (part === "endpoint") {
    return (
      <>
        <Field label="Transport">
          <select
            className="input"
            value={value.transport}
            onChange={(event) => {
              const transport = event.target.value === "usb" ? "usb" : "wifi";
              onChange({ ...value, transport });
              onTransportChange?.(transport);
            }}
          >
            <option value="wifi">Wi-Fi or Ethernet (TCP)</option>
            <option value="usb">USB (adb)</option>
          </select>
        </Field>
        {value.transport === "usb" ? (
          <Field
            label="USB device"
            hint="Needs USB debugging on the device and adb on this PC. Forwards a local port to device port 1445."
          >
            <select
              className="input"
              value={value.usbSerial}
              onChange={(event) => onChange({ ...value, usbSerial: event.target.value })}
            >
              <option value="">Auto (only attached device)</option>
              {/* A saved serial stays selectable while the device is unplugged */}
              {value.usbSerial && !usbDevices.some((device) => device.serial === value.usbSerial) && (
                <option value={value.usbSerial}>{value.usbSerial} (not attached)</option>
              )}
              {usbDevices.map((device) => (
                <option key={device.serial} value={device.serial} disabled={device.state !== "device"}>
                  {device.model ? `${device.model} - ` : ""}
                  {device.serial}
                  {device.state !== "device" ? ` (${device.state})` : ""}
                </option>
              ))}
            </select>
          </Field>
        ) : null}
        {value.transport === "usb" ? (
          usbPort ? (
            <Field label="Device port" hint="The port the app listens on, reached through adb.">
              <input className="input" type="number" min={1} max={65535} value={value.port} onChange={number("port")} />
            </Field>
          ) : null
        ) : (
          <>
            <Field label="Device address">
              <input
                className="input"
                value={value.host}
                onChange={(event) => onChange({ ...value, host: event.target.value })}
                placeholder="192.168.1.42"
                inputMode="url"
                autoComplete="off"
                spellCheck={false}
              />
            </Field>
            <Field label="Port">
              <input className="input" type="number" min={1} max={65535} value={value.port} onChange={number("port")} />
            </Field>
          </>
        )}
      </>
    );
  }

  return (
    <>
      <Field label="Width">
        <input className="input" type="number" value={value.width} onChange={number("width")} />
      </Field>
      <Field label="Height">
        <input className="input" type="number" value={value.height} onChange={number("height")} />
      </Field>
      <Field label="Host width">
        <input className="input" type="number" value={value.hostWidth} onChange={number("hostWidth")} />
      </Field>
      <Field label="Host height">
        <input className="input" type="number" value={value.hostHeight} onChange={number("hostHeight")} />
      </Field>
      <Field label="Encoder id" hint="Echoed back in frame acknowledgements. Leave at 1.">
        <input className="input" type="number" value={value.encoderId} onChange={number("encoderId")} />
      </Field>
      <FieldGroup label="Client codecs" wide>
        {CODEC_LABELS.map(([key, label]) => (
          <Check
            key={key}
            label={label}
            checked={value.codecs[key]}
            onChange={(checked) => onChange({ ...value, codecs: { ...value.codecs, [key]: checked } })}
          />
        ))}
      </FieldGroup>
    </>
  );
}
