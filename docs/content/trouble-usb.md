---
id: trouble-usb
title: USB is not detected
section: Troubleshooting
order: 40
keywords: usb not detected, cable, charge only, unauthorized, adb not installed, no usb permission, app not running, usb debugging off, tethering off, accessory not available, driver
platforms: both
links: host:/diagnostics = Open host Diagnostics; host:/settings = Open host Settings; android:settings/connection = Open Connection settings
---
Start with the **USB status** list on the device (Home or Settings, Connection) and the **Available devices** card on the PC. Both name the missing step.

## Nothing happens when the cable is plugged in

- Use a cable that carries data. Many cables only charge. Test the cable with file transfer.
- Try another USB port, directly on the PC and not through a hub.
- The device shows "No USB cable to a computer is connected" until it sees a computer on the cable.

## The PC shows "adb not installed"

The USB debugging bridge needs adb. Install the Android platform tools and make sure `adb` can be started from a command prompt. The host looks again by itself.

## The PC shows "USB debugging not allowed yet"

Unlock the device. Android shows a question asking whether to allow USB debugging from this computer. Choose **Allow**. If the question does not appear, unplug and plug the cable, or switch USB debugging off and on in Developer options.

## The device says USB debugging appears to be off

Switch on **USB debugging** in Developer options. If Developer options are hidden, find **Build number** in the Android settings (often under Software information) and tap it seven times. Some devices hide this setting from apps; if the PC already lists the device, the message can be ignored.

## The PC shows "App not installed" or "App not running"

Install UberDisplay on the device, or open it. The host offers **Open the app on the device** when the app is installed and not running.

## The PC shows "Not listening"

The app runs and does not listen on its port. Bring the app to the front. If **Listening port** was changed on the device, set **Tablet port** on the PC to match.

## The PC shows "No USB permission"

The PC may not open the device. On Linux, install the udev rules for Android devices and plug the device in again.

## Direct USB accessory does not connect

- On the device, **USB status** shows whether a PC has opened the link, whether UberDisplay is allowed to use it, and whether it is open. Use **Connect over USB**, then unplug and plug the cable.
- On the PC, the message "Direct USB accessory mode is not available in this build" means the host cannot use this mode yet. Set the USB mode of the device to **USB debugging bridge**.
- On Windows the mode needs a USB driver. See [Direct USB accessory](topic:usb-direct-accessory#on-the-pc).

## USB tethering shows no address

- Switch on **USB tethering** in the Android settings. The app cannot do it.
- Tethering switches off when the cable is unplugged. Switch it on again.
- Some devices offer USB tethering only while a SIM card or a Wi-Fi connection is present.

## The device connects over Wi-Fi although the cable is attached

Check **Preferred route** in the settings of the device on the host. **Automatic** uses USB while the cable is attached. A session that already runs over Wi-Fi is not moved to a cable that is plugged in later; disconnect and connect again.

## USB detection is off or failing

The Devices view says "USB detection is off" or "USB detection is failing" with the reason. **Look again** and **Refresh USB devices** ask for a new look. The Diagnostics view has **Refresh USB discovery** and shows what adb reports.
