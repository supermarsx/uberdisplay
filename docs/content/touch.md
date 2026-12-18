---
id: touch
title: Touch
section: Using the device
order: 40
keywords: touch, finger, multi-touch, gestures, two-finger tap, three-finger tap, contact size, palm
platforms: both
links: android:settings/input = Open Input settings; host:/input = Open Input
---
On Second screen, finger touches are sent to the PC and act on the display that is being shown.

## What is sent

- Every finger, with its position and whether it is down, moving or lifted.
- The contact size of each finger, when **Send finger contact size** is on. Turn it off if touches feel jumpy.

Positions are mapped onto the display the device shows.

## Gestures

Settings, Input, **Touch gestures on the second screen**:

| Setting | Default | Effect |
| --- | --- | --- |
| Two-finger tap | Empty | A shortcut sent when two fingers tap together. |
| Three-finger tap | Empty | A shortcut sent when three fingers tap together. |
| Multi-finger tap time (ms) | 300 | The longest touch that still counts as such a tap. |
| Multi-finger tap movement (dp) | 24 | How far the fingers may move and still count as a tap. |

Shortcuts use the same syntax as the macro pad, for example `Ctrl+Z`. See [Macro pad](topic:macro-pad#writing-a-shortcut).

## Touch and the pen

With **Palm rejection** on, finger touches are ignored while the pen is near the screen and for a short time after it leaves. See [Pen and S Pen](topic:pen#palm-rejection).

## On the PC

- Touch reaches Windows only when touch input is switched on in the Input view of the host. It is off by default.
- All devices share ten touch contacts on the PC. When all ten are in use, further fingers are ignored until one lifts.
- Touch needs Windows 10 version 1809 or later.

## Switching touch off

Settings, Input, **Touch** stops the device from sending finger touches. The pen keeps working.

## Related

- [Remote input and safety](topic:remote-input)
- [Second screen](topic:second-screen)
