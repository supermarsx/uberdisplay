---
id: overview
title: Overview and requirements
section: Getting started
order: 10
keywords: tablet, phone, introduction, about, what is, requirements, second screen, compatibility, supported, android version, windows version
platforms: both
links: host:/ = Open Devices; android:screen/guide = Run the setup guide
---
UberDisplay uses an Android device as an extra screen and input surface for a PC. It has two parts that work together.

- **UberDisplay** on the device shows the picture the PC sends and sends touch, pen and key input back.
- **UberDisplay Host** on the PC captures a display, encodes it as video, sends it to the device, and applies the input it receives.

The PC always opens the connection. The device listens, the host dials it, over the local network or through a USB cable.

## What the device can be

| Mode | What it does |
| --- | --- |
| Second screen | Shows a display of the PC. Touch and pen on the device act on that display. |
| Keyboard | A full PC keyboard on the device screen. |
| Macro pad | A grid of buttons, each sending a keyboard shortcut to the PC. |
| Touchpad | Moves the pointer of the PC, clicks and scrolls. Shows no picture. |

Several devices can be connected to one PC at the same time. The picture goes to one device at a time; the others keep working as keyboard, macro pad, touch and pen input. See [Several devices](topic:multiple-devices).

## Requirements

| Part | Requirement |
| --- | --- |
| Device | Android 5.0 (API 21) or later. A hardware video decoder for H.264 or H.265 is expected; the app lists what the device has under Settings, Display. |
| PC | Windows 10 or 11 for the full feature set. Touch and pen input need Windows 10 version 1809 or later. |
| Network | For Wi-Fi or Ethernet: both on the same local network, with devices allowed to reach each other (no client isolation). |
| USB | A cable that carries data, not a charge-only cable. The USB debugging bridge also needs `adb` on the PC. |
| Extended desktop | Showing an extra desktop area, not a copy of an existing display, needs the virtual display driver on Windows. See [Virtual display](topic:virtual-display). |

The host window also runs on Linux and macOS, where some views are limited. The Driver view is Windows only.

## Status of the project

UberDisplay is in development. Some paths are implemented in the apps and not yet confirmed on real hardware. The pages of this documentation say so where it matters, for example for the direct USB accessory mode and for pen and touch input on Windows.

> Warning: The network connection is not encrypted and the PC is not authenticated by the protocol. Use it on a private network that you trust. See [Permissions and privacy](topic:permissions-privacy).

## Where to go next

- [Install the app on the device](topic:install-android)
- [Install the host on the PC](topic:install-host)
- [First run on the device](topic:first-run-android)
- [Connect over Wi-Fi or Ethernet](topic:connect-network)
- [Connect over USB](topic:usb-overview)
