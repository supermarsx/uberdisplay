---
id: virtual-display
title: Virtual display
section: Host
order: 50
keywords: virtual display, driver, vdd, extend desktop, extra monitor, idd, install driver, service, gpu, hdr, display count, xvfb, linux
platforms: host
links: host:/driver = Open Driver; host:/display = Open Display & codec
---
A virtual display is a display that exists only in software. Windows treats it as an extra monitor, so the device can show its own desktop area and not a copy of a real monitor.

## Without a virtual display

The host can capture any display that Windows already has. The device then shows a copy of that display. This needs no driver.

## The Driver view (Windows)

| Card | Contents |
| --- | --- |
| Driver manager | Whether the driver is installed and active, and the actions to install, enable and remove it. Installing needs administrator rights once. |
| Service | **Install service**, **Start service**, **Stop service** and **Service status** for the service the driver talks to. |
| Driver options | HDR, logging and driver flags such as **Prevent spoof**, **CEA override** and **Hardware cursor**. |
| GPU name | The exact adapter name from the Windows display settings, with **Apply GPU**. |

If the options cannot be reached, the view shows "pipe unavailable" or "Service not running. Install and start the VDD service."

## Creating displays

**Display & codec**, **Virtual displays**:

- **Label** names new outputs.
- **Display count** with **Apply count** sets how many virtual displays exist.
- The list shows the virtual displays that were detected, or "No virtual displays detected. Install the driver and create a display."

After a virtual display exists, choose it as **Target display**, or as **Display this device drives** for one device.

## Arrangement and mode

The host asks the driver for a number of displays only. It does not set the mode of a display and does not arrange displays. Use the display settings of Windows to place the virtual display next to the others and to choose its resolution.

## Linux

On Linux the host can start Xvfb as a virtual display. **Linux virtual display** sets the base display, width, height and depth. Applying restarts any running Xvfb.

## The status bar

The status bar shows "Driver active", "Driver installed" or "Driver not installed".

> Warning: The repository does not contain a finished, signed display driver. The Driver view manages a driver and service when they are present on the PC. Do not install an unsigned or unknown driver on a PC you depend on.

## Related

- [Stream settings and choosing a screen](topic:stream-settings)
- [Settings for each device](topic:per-device-settings)
