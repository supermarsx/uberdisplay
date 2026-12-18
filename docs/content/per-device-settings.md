---
id: per-device-settings
title: Settings for each device
section: Host
order: 20
keywords: per-device, device settings, override, defaults, reset to default, preferred route, usb mode, auto connect, address and port, display this device drives, stream size, encoder
platforms: host
links: host:/ = Open Devices
---
Every setting of the host that concerns a device has a default for all devices and can have its own value for one device. A device without a value of its own follows the default.

## Where they are

Open the **Devices** view and expand **Settings for** on the row of a device. The defaults are on the views named below.

## How overrides work

- A field left empty follows the default. The row shows the default it follows.
- A field with a value applies to that device only.
- **Reset to default** removes the value of the device.
- Stream settings apply the next time a stream to the device is started. Input settings apply at once.

## Connection

| Setting | Effect |
| --- | --- |
| Preferred route | Automatic, USB only or Wi-Fi only. Shown when the device is known by cable and by address. |
| USB mode | USB debugging bridge or Direct USB accessory, or the host default. |
| Connect automatically | Connects when the host starts or the device is plugged in, and reconnects when the link drops. |
| Address and port | The address and port used over Wi-Fi or Ethernet. |

## Display and virtual display

| Setting | Effect |
| --- | --- |
| Display this device drives | The display captured for this device, and the one its touch and pen land on. Empty follows the display of the session. |
| Mode | The size and refresh rate of the stream. Empty follows what the device reports. |

Two devices can be set to the same display. They then show the same picture and their touch and pen land on the same display; the row names the other device.

This build does not change the mode of a Windows or virtual display and does not track how displays are arranged. Set those in the display settings of Windows.

## Stream

| Setting | Default it follows |
| --- | --- |
| Video encoder (codec) | Display & codec |
| Quality (10 to 100) | Display & codec |
| Frame rate cap (Hz) | Display & codec |
| Keyframe interval (frames) | Display & codec |
| Stream size | The mode saved for the device, else what the device reports |
| Encoder | Automatic: a hardware encoder when one works, the software encoder otherwise. Hardware only and Software only force one. |

The row "A stream to this device now would be" shows the result of all of the above.

## Remote input and pen

Each input switch and pen setting of the Input view can be set for one device. See [Remote input and safety](topic:remote-input).

## Settings sync

| Setting | Effect |
| --- | --- |
| Sync settings with this device | Switches profile sync on or off for the device. |
| Settings profile | **Share settings with my other devices** or **Keep this device's settings separate**. |

See [Settings sync](topic:settings-sync).

## What the device reports

The row shows what the device reported when it connected: model, app version, screen size and refresh rate, and with a current app its display modes, HDR formats and decoder limits.
