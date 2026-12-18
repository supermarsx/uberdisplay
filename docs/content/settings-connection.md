---
id: settings-connection
title: Settings: Connection
section: Settings reference
order: 10
keywords: connection settings, device name, connection mode, usb mode, network to listen on, announce, allowed pcs, sync, listening, background, port, tcp no-delay, keep alive, send interval, idle timeout, restart listener
platforms: android
links: android:settings/connection = Open Connection settings
---
The Connection tab holds everything about how a PC reaches the device.

## This device

| Setting | Default | What it does |
| --- | --- | --- |
| Address for the PC | | Shows the address and port to enter in the host. |
| Device name | Empty | The name shown on the PC and announced on the network. The PC can also set it. |
| Preferred connection mode | Wi-Fi / Ethernet | Wi-Fi / Ethernet or USB cable. |
| How the USB cable is used | USB debugging bridge | USB debugging bridge, Direct USB, or USB tethering. Enabled while USB cable is chosen. See [Connect over USB](topic:usb-overview). |
| Connection mode hint, About the USB modes | | Short explanations of the choices above. |
| USB status | | What is in place for the chosen USB mode and what to do next. |
| Open Developer options | | Opens the system screen where USB debugging is switched on. |
| Open tethering settings | | Opens the system screen where USB tethering is switched on. |
| Connect over USB | | Asks Android for the direct USB link again. |
| Network to listen on | Automatic | Automatic, Wi-Fi only, Ethernet only or Any network. The USB cable always works. |
| About this choice | | Explains Network to listen on. |
| Announce this device on the network | Off | Lets hosts on the network find the device. Announces its name and model. See [Find devices on the network](topic:discovery). |

## Who can connect

| Setting | Default | What it does |
| --- | --- | --- |
| Allowed PCs | Any PC on the network | Any PC, only approved PCs, or only one address. |
| The only PC address allowed | Not set | The one address that may connect when Allowed PCs is Only one address. |
| Approved PCs | | Opens the PCs screen to allow, block or forget each PC. |
| How this is checked | | A PC that is not allowed is turned away before anything it sends is read. |

A PC that is not allowed is turned away before anything it sends is read. See [Allowed PCs](topic:allowed-pcs).

## The PCs and settings sync

| Setting | Default | What it does |
| --- | --- | --- |
| Sync settings with this PC | On | The macro pad, keyboard, pen settings and appearance follow the user to every device that connects to the same PC. |
| Sync status | | The last sync and its direction. |
| Sync now | | Compares the settings with the copy of the PC. The newer one wins. |
| PCs | | The PCs the device has met. |

## Listening

| Setting | Default | What it does |
| --- | --- | --- |
| Keep listening in the background | Off | The app always listens while it is open. With this on it also keeps listening after it leaves the screen. |
| Open Second screen when the PC starts streaming | On | Opens Second screen when a PC that connected on another screen starts sending video. Off: the app asks first. |
| Keep listening after leaving the app | Stop straight away | Stop straight away, for 10 seconds, or for 60 seconds. Applies while no PC is connected. |

A running session is never cut because the app left the screen.

## Port and socket

| Setting | Default | What it does |
| --- | --- | --- |
| Listening port | 1445 | The port the PC connects to. From 1024 to 65535. The host must use the same number. |
| Send immediately (TCP no-delay) | On | Lowest input delay. Turn off only on a very poor network. |
| Keep the connection alive | On | Notices sooner when the PC has gone away. |
| Send interval | 4 ms | How often queued input is sent: 1, 2, 4, 8 or 16 ms. Shorter is quicker and uses a little more battery. |
| Disconnect a silent PC | Never | Never, or after 30 seconds, 2 minutes or 10 minutes without data. |

## Live status

| Item | What it shows |
| --- | --- |
| TCP port | The port, the listener state, the number of connections and how many were turned away. |
| Last PC address | The address of the last PC that connected. |
| TCP packets | Packets received and sent. |
| TCP outbox | Packets waiting to be sent. |
| Restart listener | Closes the connection and listens again with the settings above. |
| Reset TCP counters | Clears the packet and connection counts. |
| Direct accessory mode | The state of the direct USB link. |
