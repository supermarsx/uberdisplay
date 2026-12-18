---
id: first-run-host
title: First run on the PC
section: Getting started
order: 50
keywords: tablet, first start, host, add device, devices view, getting started, navigation, title bar, status bar
platforms: host
links: host:/ = Open Devices; host:/input = Open Input
---
The host opens on the **Devices** view. The first tasks are adding a device, starting a stream and deciding which input the device may send.

## The window

- The **sidebar** lists the views: Devices, Session, Display & codec, Driver (Windows only), Input, Settings, Diagnostics, About and Help.
- The **title bar** shows how many devices are connected and holds the theme switch and window controls.
- The **status bar** shows the session state, the driver state, the frame rate and bitrate while streaming, and the protocol version.

## Add the first device

**Over USB.** Plug the device in, unlock it, and allow USB debugging when Android asks. The device appears under **Available devices** within a few seconds with **Add** and **Add and connect**.

**Over Wi-Fi or Ethernet.** Choose **Add device**, enter the address the device shows on its Home screen and the port (1445 unless changed on the device), then **Save and connect**.

See [Connect over Wi-Fi or Ethernet](topic:connect-network) and [Connect over USB](topic:usb-overview).

## Start the stream

On the row of a connected device choose **Stream here**, or open the **Session** view and choose **Start session**. On the device, open **Second screen**. See [Stream settings and choosing a screen](topic:stream-settings).

## Allow input

Keyboard, touch and pen from devices are off until they are switched on in the **Input** view. See [Remote input and safety](topic:remote-input).

## If the window says the backend is not reachable

The banner "The host backend is not reachable" means the window is showing the interface without the host process behind it, for example when the page is opened in a browser. Values are empty and actions fail until the host answers. **Try again** asks once more.

> Note: A first-run guide for the host is being built. Until it is confirmed, this page describes the steps by hand.
