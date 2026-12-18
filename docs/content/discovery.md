---
id: discovery
title: Find devices on the network
section: Connecting
order: 20
keywords: discovery, announce, mdns, dns-sd, bonjour, zeroconf, find automatically, available devices, network name
platforms: both
links: android:settings/connection = Open Connection settings; host:/ = Open Devices
---
A device can announce itself on the local network so that a host can list it without anyone typing an address.

## On the device

Settings, Connection, **Announce this device on the network**. It is off by default, because the announcement contains the name and model of the device.

While it is on, the device announces itself when all of these are true:

- the device is listening,
- the connection is Wi-Fi / Ethernet or USB tethering,
- the device has a network address.

It is not announced over the USB debugging bridge or the direct USB accessory link.

Home shows the state under the status line, for example "Announced on the network as Galaxy Tab S8". If the name is already taken on the network, the system adds a number and the app shows the name actually in use.

## What is announced

| Item | Value |
| --- | --- |
| Service type | `_uberdisplay._tcp` |
| Port | The listening port of the device |
| Name | The device name, or the model when no name is set |
| Details | The device id, name, model, app version and protocol version |

Nothing else is sent, and the host never scans address ranges.

## On the PC

Devices that are found appear under **Available devices** on the Devices view, with **Add** and **Add and connect**.

> Note: In the host build this page was written against, the Devices view states that devices on Wi-Fi are not found automatically yet and offers **Add by address**. Finding announced devices on the host is being built. If the device is not listed, add it by its address. See [Connect over Wi-Fi or Ethernet](topic:connect-network).
