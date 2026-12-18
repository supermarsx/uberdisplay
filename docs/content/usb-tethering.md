---
id: usb-tethering
title: USB tethering
section: Connecting
order: 70
keywords: tethering, usb tethering, rndis, ncm, network over cable, hotspot, cable network
platforms: both
links: android:settings/connection = Open Connection settings; host:/ = Open Devices
---
With USB tethering the cable becomes a small network between the device and the PC. UberDisplay then connects the same way as over Wi-Fi, using the address of that cable network.

## Steps

1. On the device choose **USB**, then **Tethering**.
2. Plug the device into the PC.
3. Choose **Open tethering settings** and switch on **USB tethering** in the Android settings. The app cannot switch it on.
4. Back in UberDisplay, the address card shows the address that belongs to the cable.
5. On the PC, add the device by that address and the port shown. See [Connect over Wi-Fi or Ethernet](topic:connect-network#on-the-pc).

## Things to know

- A connection that arrives over the cable network is accepted whatever **Network to listen on** says.
- The PC on the cable counts as the one PC on the cable for the **Allowed PCs** setting.
- The device can be announced on the network in this mode. See [Find devices on the network](topic:discovery).
- Tethering shares the mobile or Wi-Fi connection of the device with the PC. Windows may start using it for internet access. Switch tethering off when the session is over if that is not wanted.
- Android switches USB tethering off when the cable is unplugged. It has to be switched on again after each reconnect.

## If no address appears

The app shows "USB tethering is off" until Android reports a network interface for the cable with an address. If the tethering settings cannot be opened from the app, look for **USB tethering** under Network or Connections in the Android settings.
