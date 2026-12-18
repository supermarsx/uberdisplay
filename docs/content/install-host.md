---
id: install-host
title: Install the host on the PC
section: Getting started
order: 30
keywords: install, host, windows, tauri, build, npm, rust, webview2, adb, platform tools
platforms: host
links: host:/about = Open About
---
There is no installer at the time of writing. The host is run from the source code.

## What the PC needs

- Windows 10 or 11.
- The Rust toolchain for MSVC and the Visual Studio C++ Build Tools.
- The WebView2 runtime, which Windows 11 includes.
- Node.js.
- For the USB debugging bridge: `adb` from the Android platform tools, reachable on the PATH. The host does not install it.

## Run the host

1. Get the source code from the project repository.
2. In the `pc` folder run `npm install`.
3. Run `npm run tauri:dev`. The host window opens when the build has finished.

## Optional parts

| Part | Needed for | Where |
| --- | --- | --- |
| Virtual display driver | An extra desktop area for the device, not a copy of an existing display | Driver view. See [Virtual display](topic:virtual-display). |
| USB filter driver | The direct USB accessory mode while USB debugging is off | See [Direct USB accessory](topic:usb-direct-accessory). |
| adb | The USB debugging bridge | Android platform tools |

## First start

The host opens on the Devices view. See [First run on the PC](topic:first-run-host).

## Version

The version, platform and protocol version are on the About view. The status bar at the bottom of the window shows the protocol version at all times.
