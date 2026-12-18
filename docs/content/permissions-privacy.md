---
id: permissions-privacy
title: Permissions and privacy
section: System
order: 20
keywords: permissions, privacy, microphone, camera, network, security, encryption, what is stored, what is announced, data, telemetry, firewall, trusted network
platforms: both
links: android:screen/permissions = Open Permissions; android:settings/connection = Open Connection settings
---
This page lists what the app may use on the device, what leaves the device, and what both apps store.

## Permissions on the device

Settings, Advanced, **Permissions** shows each permission, its state and where to change it.

| Permission | Kind | Used for |
| --- | --- | --- |
| Network access | Required | Lets a PC connect over Wi-Fi, Ethernet or the USB cable. Given by the system at install. |
| Microphone | Optional | Only for a SonarPen. No sound is recorded or sent. |
| Camera | Optional | Only for scanning a pairing code. The pairing link can be pasted in its place. |
| USB accessory access | Optional | For the direct USB accessory mode. The system asks when a PC opens the link. |
| Run without battery restrictions | Optional | Stops the system from ending a session in the background. |
| SonarPen calibration data | Optional | Reads the calibration saved by the SonarPen calibration app, when installed. |

Optional permissions can stay off. The feature that needs one asks when it is used.

## What is announced on the network

Nothing, unless **Announce this device on the network** is on. Then the device announces its name, model, id, app version and protocol version to the local network. See [Find devices on the network](topic:discovery).

## What the device sends to a connected PC

- Its id, name, model and app version.
- Its screen size, refresh rate, display modes, HDR formats and decoder limits.
- Touch, pen and key input, for the kinds that are switched on.
- The settings profile, when settings sync is on.

Sound from the microphone and pictures from the camera are never sent.

## What the PC sends to the device

The picture of the captured display, the pointer shape and position, the name it gives the device, and the settings profile.

## Security of the connection

> Warning: The connection is not encrypted and the protocol does not prove who the other side is. Anyone who can read the network traffic can see the picture and the input.

- Use a private network you trust. Do not use public Wi-Fi.
- Do not forward the port of the device through a router.
- Limit who can connect with [Allowed PCs](topic:allowed-pcs).
- A USB cable keeps the traffic off the network.
- Pairing stores a shared key for authenticated connections in a later version. It does not protect the connection yet.

## What is stored on the device

| Data | Where |
| --- | --- |
| Settings and the macro pad | App preferences |
| The PCs the device has met: address, name, route, times, allow or block | App preferences |
| The id of the device | App preferences |
| Pairing keys, one per PC | A file in the no-backup folder of the app, left out of cloud backup and device transfer |

Removing the app removes all of it. **Forget** on the PCs screen removes one PC.

## What is stored on the PC

In the data folder of the host: the saved devices with their names, addresses, serial numbers and settings; the stream, input and USB settings; the list of forwarded USB ports; and the synced settings profiles.

## Diagnostics

Neither app sends reports anywhere. A report leaves the device or the PC only when it is copied, shared or saved by the user, and private values can be replaced by placeholders first. See [Diagnostics and reports](topic:diagnostics).
