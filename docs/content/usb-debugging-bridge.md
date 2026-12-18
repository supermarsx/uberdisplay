---
id: usb-debugging-bridge
title: USB debugging bridge
section: Connecting
order: 50
keywords: adb, usb debugging, developer options, build number, allow usb debugging, forward, unauthorized, platform tools
platforms: both
links: android:settings/connection = Open Connection settings; host:/ = Open Devices
---
In this mode the PC reaches the device through `adb`, the Android debugging tool. No network is used. The host forwards a local port on the PC to the listening port of the device and connects through it.

## Set up the device

1. Open the Android settings, **About**, and tap **Build number** seven times. This shows **Developer options**.
2. In **Developer options** switch on **USB debugging**. Settings, Connection, **Open Developer options** in the app leads there.
3. In UberDisplay choose **USB**, then **Debugging**.
4. Plug the device into the PC. Android asks whether to allow USB debugging from this computer. Choose **Allow**, and tick **Always allow** so it is not asked again.
5. Keep UberDisplay open so that the device listens.

## Set up the PC

`adb` must be installed. The host starts the adb server only when none is running, and it does not install anything. The Diagnostics view shows which adb is in use.

## Connect

The device appears under **Available devices** within a few seconds. Choose **Add and connect**. For a device that is already saved, the host connects when the cable is attached if **Connect automatically** is on.

## States shown by the host

| State | Meaning | What to do |
| --- | --- | --- |
| Ready | The device is attached, allowed, and the app is listening. | Connect. |
| USB debugging not allowed yet | Android has not been told to trust this PC. | Unlock the device and allow USB debugging. |
| App not installed | UberDisplay is not on the device. | Install the app. |
| App not running | The app is installed and has no running process. | Choose **Open the app on the device**, or open it by hand. |
| Not listening | The app runs but does not listen. | Bring the app to the front on the device. |
| No USB permission | The PC may not open the device. | On Linux, install the udev rules for Android devices. |
| adb not installed | The host cannot find adb. | Install the Android platform tools. |

## Port

The host forwards to the listening port of the device, 1445 unless changed. If the port was changed on the device, set **Tablet port** to the same number under **Options before adding** or in the settings of the device on the host.

## Notes

- The PC on the cable counts as one PC for the **Allowed PCs** setting.
- Several devices can be attached and connected over USB at once. Each gets its own forwarded port.
- The forward is removed when the device disconnects, when the cable is unplugged and when the host exits.
