---
id: usb-overview
title: Connect over USB
section: Connecting
order: 40
keywords: usb, cable, usb modes, debugging, direct, accessory, tethering, wired, no network, compare
platforms: both
links: android:settings/connection = Open Connection settings; host:/settings = Open host Settings
---
A USB cable can be used in three ways. The choice is made on the device: on Home under **Connection**, **USB**, or in Settings, Connection, **How the USB cable is used**.

## The three modes

| Mode | Needs on the device | Needs on the PC | Network |
| --- | --- | --- | --- |
| [USB debugging bridge](topic:usb-debugging-bridge) | USB debugging switched on, and the PC allowed once | `adb` installed | None |
| [Direct USB accessory](topic:usb-direct-accessory) | Nothing. Android asks once whether UberDisplay may use the link. | A USB driver on Windows | None |
| [USB tethering](topic:usb-tethering) | USB tethering switched on in the Android settings | Nothing extra | The cable becomes a small network |

## Which one to choose

- **USB debugging bridge** is the mode the host supports fully. Choose it when USB debugging can be switched on.
- **Direct USB accessory** needs no developer setting on the device. The device side is in place. On the PC it depends on a driver and on host support that is still being completed.
- **USB tethering** uses the ordinary network connection over the cable. Choose it when debugging cannot be switched on and the accessory mode is not available.

## USB status on the device

With USB chosen, Home and Settings, Connection show a **USB status** list. Each line has a mark for done or missing, and the last line says what to do next, for example "Next: Turn on USB debugging in Developer options, and allow the PC when Android asks."

## On the PC

The host watches for devices on USB and lists them on the Devices view under **Available devices**. Host Settings, **USB** controls what happens when a device is plugged in:

- **Connect saved devices that are set to connect automatically** (on by default).
- **Also add and connect devices this PC has not seen before** (off by default).
- **Default USB mode** for devices that have no mode of their own.

Each device also has a **Preferred route** when it is known by cable and by address. See [Settings for each device](topic:per-device-settings).

## Cables

A cable must carry data. A cable that only charges produces no USB status on either side. See [USB is not detected](topic:trouble-usb).
