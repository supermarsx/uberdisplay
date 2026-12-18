---
id: trouble-connection
title: The device is not found or does not connect
section: Troubleshooting
order: 10
keywords: tablet not found, device not found, cannot connect, not listening, waiting for device, refused, turned away, timeout, firewall, client isolation, wrong address, wrong port, port in use, offline, disconnects, reconnect
platforms: both
links: host:/ = Open Devices; host:/diagnostics = Open host Diagnostics; android:settings/connection = Open Connection settings
---
Find the symptom below. Each section lists the likely causes in the order worth checking.

## The device is not listed on the PC

- Over Wi-Fi, a device has to be added by its address unless discovery finds it. Choose **Add device** and enter the address and port from the Home screen of the device.
- For discovery, **Announce this device on the network** must be on and the app must be open on the device. See [Find devices on the network](topic:discovery).
- Over USB, see [USB is not detected](topic:trouble-usb).

## Waiting for device, or the connection times out

1. Check that UberDisplay is open on the device. The device listens while the app is in front.
2. Compare the address and port on Home with the ones saved on the PC. The address of a device can change when it joins the network again.
3. Make sure both are on the same network. A guest network or a network with client isolation keeps devices from reaching each other.
4. Check **Network to listen on**. With **Wi-Fi only**, a connection that arrives over Ethernet is not accepted, and the other way round.
5. Check the firewall of the PC and of the network. The PC opens the connection to the device on port 1445.

## Home says "Not listening"

| Text on Home | Cause | What to do |
| --- | --- | --- |
| Not listening. | The setup guide has not been finished, or listening stopped. | Finish the guide, or open a session screen. |
| Not listening. Listening was paused on a session screen. | **Pause** was used in the menu. | Open the session screen and choose **Resume**. |
| Not listening. Port 1445 could not be opened; choose another port in Settings. | Another app uses the port. | Change **Listening port** on the device and use the same port on the PC. |
| Not listening. Stopped after some minutes with no PC. | **Stop listening when no PC connects** is set. | Open a session screen, or set it to Never. |

## The PC reports "Not listening" for a USB device

The app is installed and running on the device and does not listen on its port. Bring the app to the front on the device. If the port was changed on the device, set **Tablet port** on the PC to the same number.

## The device refused this PC

The host shows "The device refused this PC. Approve this PC on the device."

- With **Only PCs I approve**, answer the question on the device, or allow the PC on the PCs screen.
- With **Only one address**, enter the address of the PC, or choose another setting.
- Check that the PC is not blocked on the PCs screen.
- Over USB the same message appears when no screen of the app is open. Open the app.

See [Allowed PCs](topic:allowed-pcs).

## Connected, then disconnects

- Weak Wi-Fi: move closer to the access point or use a cable.
- **Disconnect a silent PC** set too short: set it to Never.
- The system stopped the app in the background. See the next section.
- The host reconnects by itself with a growing pause. A device set to **Connect automatically** is tried without limit.

## The device stops listening in the background

- **Keep listening in the background** is off by default. With it off, the app stops listening when it leaves the screen, unless a PC is connected.
- Android may stop the app to save power. Set **System battery optimisation** to not restricted. On Samsung devices, also take the app out of Sleeping apps. See [Battery](topic:battery#system-battery-optimisation).

## Pairing fails

See the table of messages on [Pair with a QR code](topic:pairing#messages).

## The host says the backend is not reachable

The window is running without the host process. Start the host application itself; a browser tab cannot connect to devices.

## Collect information

Open Diagnostics on both sides. The device shows the listener state, the addresses it offers and the last PC. The host shows the route, the state and the reason code for each device. See [Diagnostics and reports](topic:diagnostics).
