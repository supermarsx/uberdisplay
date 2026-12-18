---
id: settings-host
title: Settings on the PC
section: Settings reference
order: 70
keywords: host settings, appearance, theme, usb settings, default usb mode, auto connect, profiles, defaults, display & codec, driver, input view
platforms: host
links: host:/settings = Open Settings; host:/display = Open Display & codec; host:/input = Open Input
---
The settings of the host are spread over several views. Each setting is stored on the PC.

## Settings view

### Appearance

| Setting | Default | What it does |
| --- | --- | --- |
| Theme | System | System, Dark or Light. System follows the operating system and changes with it. The title bar has the same switch. |

### USB

| Setting | Default | What it does |
| --- | --- | --- |
| Connect saved devices that are set to connect automatically | On | Connects a saved device when it is plugged in. |
| Also add and connect devices this PC has not seen before | Off | Saves and connects an unknown device when it is plugged in. |
| Default USB mode | USB debugging bridge | The USB mode for devices that have none of their own. |

A device connects once it is unlocked, has allowed USB debugging and has UberDisplay open. The card also shows which adb is in use.

### Profiles and Defaults

**Profiles** and **Defaults** on this view are kept for the window only. The host does not save them yet, and they have no effect on sessions.

## Display & codec view

| Card | Settings |
| --- | --- |
| Stream defaults | Video encoder (codec), Quality (10 to 100), Frame rate limit (fps, default 120), Keyframe interval (frames), Input mode. |
| Display target | Target display. Auto uses the primary display. |
| Virtual displays | Label, Display count. |
| Linux virtual display | Base display, Width, Height, Depth. Linux only. |

See [Stream settings and choosing a screen](topic:stream-settings).

## Driver view

Windows only. Driver manager, service, driver options and GPU name. See [Virtual display](topic:virtual-display).

## Input view

| Setting | Default |
| --- | --- |
| Accept remote input | On |
| Keyboard | Off |
| Touch | Off |
| Pen | Off |
| Pen pressure, curve, range, tilt, eraser, barrel button | See [Remote input and safety](topic:remote-input#pen-settings-on-the-pc) |
| Palm rejection and Keep ignoring touch for (ms) | See the same page |

## Devices view

Settings of one device: route, USB mode, automatic connection, address and port, display, stream, input and sync. See [Settings for each device](topic:per-device-settings).

## Where the host stores settings

In its data folder, as separate files for the saved devices, the stream settings, the input settings, the USB settings and the synced profiles.
