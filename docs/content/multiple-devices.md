---
id: multiple-devices
title: Several devices and their names
section: Host
order: 10
keywords: multiple devices, several tablets, names, rename, device name, active device, saved devices, forget, connect all, auto connect, reconnect, routes
platforms: both
links: host:/ = Open Devices
---
One PC can have several devices connected at the same time. The **Devices** view lists every device the host knows, how it is reached, and what it is doing.

## Saved and available devices

- **Saved devices** are devices that were added. Each keeps its own name, input settings, display and stream settings.
- **Available devices** are devices the host detected and that are not saved yet. **Add** saves one; **Add and connect** also connects it.

**Connect all** connects every saved device. **Forget** removes a saved device from the host.

## States

| State | Meaning |
| --- | --- |
| Offline | Not connected and not being tried. |
| Connecting | The host is opening the connection. |
| Waiting for device | The device does not answer. The host keeps trying. |
| Connected | The connection is up. |
| Error | The connection failed. The row says why. |

A dropped connection is tried again with a growing pause: 1.5, 3, 6, 12 and 20 seconds, then every 30 seconds. A device set to connect automatically is tried without limit. Other devices get four attempts after a drop.

## What each device does

The picture goes to one device at a time, the **active** device. **Stream here** on another device moves the stream to it. Other connected devices keep working as keyboard, macro pad, touch and pen input.

| Input | With several devices |
| --- | --- |
| Keyboard | Keys from all devices go to the one keyboard of the PC. A key held on two devices is released when the last one lets go. |
| Touch | All devices share ten touch contacts. |
| Pen | There is one pen. It belongs to the device whose pen came into range first, until that pen leaves. |

When a device disconnects, everything it was holding is released. The input of the other devices is not affected.

## Names

A device has a name on the host and a name of its own.

- **Rename** on the device row sets the name. With a current app on the device, the new name is sent to the device and shown there under Settings, Connection, **Device name**.
- A name set on the device is reported to the host and shown as "calls itself".
- With an older app on the device, names set on the host stay on the PC.

The device name is also the name announced on the network when announcing is on.

## One device, two routes

A device known by its cable and by its address is one device. **Preferred route** decides how it is reached:

| Choice | Effect |
| --- | --- |
| Automatic | USB while the cable is attached, Wi-Fi otherwise. When the cable is unplugged during a session, the host connects again over Wi-Fi and the stream resumes. |
| USB only | Never falls back to Wi-Fi. |
| Wi-Fi only | Never uses the cable. |

A session running over Wi-Fi is not interrupted to move it onto a cable that is plugged in later.

## Related

- [Settings for each device](topic:per-device-settings)
- [Settings sync](topic:settings-sync)
