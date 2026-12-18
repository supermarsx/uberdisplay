# Direct Android USB acceptance

This is a prototype test plan, not instructions to install a driver or a
claim that the cable path works. The isolated Android code is not wired into
the app's foreground UI or the Windows host. Wi-Fi and Ethernet use the
separate IP path.

## Gate 1: accessory discovery and permission

- Start the Android app in the foreground. An explicit USB action enumerates
  the current accessories with `UsbManager`, verifies the selected accessory,
  and opens it after Android grants permission. Decline once and confirm that
  no descriptor or decoder opens.
- In the first demo, do not depend on plug-to-launch. The manifest's current
  receiver does not implement the Activity attach intent. For that separate
  milestone, use a narrowly scoped Activity and re-check the live accessory
  instead of trusting an intent extra. Keep detach tied to the active session.
- The current Android filter matches manufacturer `UberDisplay`, model
  `AOAP`, version `1`. Send an explicit accessory version for compatibility.
  Keep media protocol versions in the stream. If adding plug-to-launch,
  consider dropping the filter's version match, with a matching/nonmatching
  accessory and older-Android compatibility test.
- Check app open vs app closed, wrong accessory, denied permission, and rapid
  repeat plug/unplug. No claim that a blocked native read wakes on detach
  until tested on an actual device.

[Android accessory guide](https://developer.android.com/develop/connectivity/usb/accessory)

## Gate 2: Windows identifies and opens both USB modes

Use one selected test phone, a data cable, and USB debugging off. Start
read-only: record the current interface/driver and physical port location.
Prove the host can open the selected normal-mode device and request accessory
mode using AOA. Wait for removal and arrival and correlate the same physical
port; a common Google VID/PID by itself must not select a phone. Record the
second interface/driver, verify its bulk IN/OUT endpoints, and exercise a
short synthetic request/response. Do not select or claim the ADB interface.

If access fails before or after re-enumeration, record the exact interface
and failure. WinUSB being present does not prove that either required
interface is bound to it. Do not replace USB drivers broadly, assume an
unsigned INF will be accepted, or infer certificate costs from this test.
Unplug/replug must return the fixture to its original mode before repeating.

[Android Open Accessory protocol](https://source.android.com/docs/core/interaction/accessories/aoa)
· [Windows WinUSB matching](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/automatic-installation-of-winusb)
· [Windows physical location paths](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/devpkey-device-locationpaths)

## Gate 3: actual video and reconnection

With Wi-Fi and Ethernet disabled on both ends, send known alternating
H.264 marker frames from Windows. Confirm decoded pixels on the Android
surface, input return, and acknowledgments confined to the USB session.
A frame receipt or decoder enqueue is not evidence that the pixels were
displayed. Unplug during activity, check that worker and decoder retire,
and replug into a fresh session without old acknowledgments. Repeat HEVC
separately where both endpoints have verified codec support.
