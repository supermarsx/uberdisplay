---
id: usb-direct-accessory
title: Direct USB accessory
section: Connecting
order: 60
keywords: direct usb, accessory, aoa, aoap, android open accessory, windows driver, filter driver, winusb, no debugging
platforms: both
links: android:settings/connection = Open Connection settings
---
In this mode the PC opens the device as a USB accessory and both sides exchange data directly over the cable. It needs neither USB debugging nor a network.

## On the device

1. Choose **USB**, then **Direct**.
2. Plug the device into the PC.
3. When the host starts the link, the device briefly reconnects and Android asks whether to open UberDisplay for this accessory. Allow it.

Settings, Connection shows the state under **USB status** and **Direct accessory mode**:

- whether a PC has opened a direct USB link,
- whether UberDisplay is allowed to use it,
- whether the link is open,
- the last problem, when there was one.

**Connect over USB** asks Android for the link again. If that does not help, unplug the cable and plug it in again.

If the device reports "This device does not support USB accessory mode", use the USB debugging bridge or USB tethering.

## On the PC

The PC must be able to send the commands that switch the device into accessory mode, and then to read and write the accessory.

- On Windows this needs a driver. The project contains a USB filter driver package (`uberdisplay_usbflt`) that performs the switch while USB debugging is off, and a WinUSB binding for the device once it is in accessory mode.
- The host offers **Direct USB accessory** as a USB mode for each device and as the default USB mode.

> Warning: The Windows driver package has been compiled and checked statically. It has not been signed with a production certificate, installed or tested against a device. Do not install an unsigned driver on a PC you depend on.

> Note: In the host build this page was written against, a device set to Direct USB accessory fails to connect at once with the message that the mode is not available in this build, and the connection is not retried. Set the USB mode of the device to **USB debugging bridge** until the host supports the accessory link.

## Behaviour of the link

- One PC is served at a time across all connection types. The first link wins.
- Each side sends a heartbeat when it has been silent for one second. Five seconds without data from the PC ends the session on the device, which then waits for the next start on the same link.
- The device is not announced on the network in this mode.

## Related

- [Connect over USB](topic:usb-overview)
- [USB is not detected](topic:trouble-usb)
