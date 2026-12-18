---
id: connect-network
title: Connect over Wi-Fi or Ethernet
section: Connecting
order: 10
keywords: wifi, wi-fi, ethernet, lan, network, ip address, port, 1445, manual address, tcp, add device, same network
platforms: both
links: host:/ = Open Devices; android:settings/connection = Open Connection settings
---
Over a network the PC connects to the address of the device. Wi-Fi and wired Ethernet work the same way. A USB-C Ethernet adapter on the device counts as Ethernet.

## On the device

1. On Home set **Connection** to **Wi-Fi / Ethernet**.
2. Read the address and the port from the address card. The port is 1445 unless it was changed.
3. Keep the app open. The device listens while the app is in front.

If the card says "Not on a network", connect the device to Wi-Fi or Ethernet first.

## On the PC

1. Open **Devices** and choose **Add device**.
2. Enter the device address and the port. A name is optional; left empty, the host names the device after its address or model.
3. Choose **Save and connect**.

The device row then shows **Connected**. The host remembers the device and offers **Connect** from then on. With **Connect automatically** the host connects when it starts and reconnects when the link drops.

## Which network the device listens on

Settings, Connection, **Network to listen on**:

| Choice | Effect |
| --- | --- |
| Automatic | Shows the address the PC is most likely to reach. |
| Wi-Fi only | Accepts connections that arrive on Wi-Fi only. |
| Ethernet only | Accepts connections that arrive on Ethernet only. |
| Any network | Accepts connections on every network interface. |

The USB cable works whatever is chosen here.

## A direct Ethernet cable

Two machines joined by one cable with no router have no automatic addresses. Give both a fixed address in the same subnet, then connect to the address of the device.

## Who may connect

By default any PC on the network can connect. To restrict that, see [Allowed PCs](topic:allowed-pcs).

> Warning: The connection is not encrypted. Do not use it on public networks and do not forward the port through a router.

## Related

- [Find devices on the network](topic:discovery)
- [Pair with a QR code](topic:pairing)
- [The device is not found or does not connect](topic:trouble-connection)
