---
id: pairing
title: Pair with a QR code
section: Connecting
order: 30
keywords: pair, pairing, qr, qr code, scan, camera, pairing link, token, uberdisplay://pair
platforms: both
links: android:screen/pair = Open Pair with a PC
---
Pairing connects a device and a PC without typing an address. The PC shows a code, the device scans it, and the PC connects to the device straight away.

## Steps

1. On the PC, show the pairing code for a new device in UberDisplay Host.
2. On the device, open **Pair with a PC** from Home, from the Connection step of the setup guide, or from the PCs screen.
3. Allow the camera when asked and hold the code inside the frame.
4. The device shows "Paired with" and the name of the PC. **Open the display** opens Second screen.

The device and the PC must be on the same network.

## Without a camera

Copy the pairing link on the PC, send it to the device, and paste it into **Pairing link**. The link starts with `uberdisplay://pair?`.

## What pairing changes on the device

- The PC is recorded as paired and allowed. The device does not ask about it again.
- If the connection was set to USB, it is changed to Wi-Fi.
- The device starts listening if it was not.
- A key shared by the device and the PC is stored in app-private storage that is left out of backups. It is kept for authenticated connections in a later version and is not used on the connection yet.

If **Allowed PCs** is set to **Only one address**, the paired PC still cannot connect until that setting is changed. The device says so after pairing.

## Limits of a code

A code can be used once and expires. The device refuses an expired code without contacting the PC, so the date and time of the device must be right.

## Messages

| Message | What to do |
| --- | --- |
| This is not an UberDisplay pairing code | Scan the code shown in UberDisplay Host. |
| This code has expired | Show a new code. If that also fails, check the date and time on the device. |
| The PC could not be reached | Check that both are on the same network and that the firewall of the PC allows UberDisplay. |
| The PC did not answer | Keep the code open on the PC and scan again. |
| This code was already used | Show a new code. |
| The PC is pairing with another device | Wait a moment and scan again. |
| The answer could not be confirmed as coming from the PC that showed the code | Nothing was saved. Show a new code and scan again. |

## Camera use

The camera is used only on this screen and only to read the code. No picture is saved or sent.

> Note: The device side of pairing is complete. The host screen that shows the code is being built and could not be confirmed when this page was written.
