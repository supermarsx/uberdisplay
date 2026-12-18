---
id: remote-input
title: Remote input and safety
section: Host
order: 40
keywords: remote input, input, safety, keyboard injection, touch injection, pen injection, enable input, master switch, permissions, pressure curve, palm rejection, barrel button, release keys, control pc
platforms: host
links: host:/input = Open Input
---
Remote input is what connected devices may control on the PC. A device that is allowed to send keys can type anything a keyboard can, so each kind of input is switched on separately.

## The switches

**Input** view, **Remote input (keyboard, touch)**:

| Switch | Default | Effect |
| --- | --- | --- |
| Accept remote input | On | The master switch. When it is off, nothing below is applied. |
| Keyboard | Off | Keys and macros from devices. |
| Touch | Off | Finger touches from the second screen. |
| Pen | Off | Pen input from the second screen. |

Nothing is applied until at least one kind is switched on.

## Defaults and one device

**Settings to edit** chooses between **Defaults for all devices** and one device. A device can have its own value for any setting; without one it follows the default. Changes are saved on the PC and apply at once.

Switching an input off releases the keys or pointers it still holds.

## Pen settings on the PC

| Setting | Effect |
| --- | --- |
| Pressure | Off: every stroke is reported at one fixed pressure. |
| Pressure curve | 1 is linear. Below 1 gives more pressure for a light touch, above 1 less. The range is 0.25 to 4. |
| Lowest pressure (%), Highest pressure (%) | The range the pressure is mapped onto. |
| Tilt | Whether the angle of the pen is passed on. |
| Eraser | Off: the eraser end draws like the tip. |
| Barrel button acts as | Barrel button (a right-click in most applications), eraser, or ignored. |
| Palm rejection | Touch from a device is ignored while the pen of that device is in range. |
| Keep ignoring touch for (ms) | How long touch stays ignored after the pen leaves. 0 to 5000. |

These are applied after the Pen settings of the device.

## What is being applied now

**Injecting now** shows, for the active device, which kinds of input are being applied, the counts of key events and pointer frames, and any error from Windows. "Input blocked" means Windows refused the input; the message from Windows is shown.

## Safety

- Leave keyboard input off on a PC where a device on the network should not be able to type.
- The connection is not encrypted and the PC does not prove who it is. Restrict who can reach the device with [Allowed PCs](topic:allowed-pcs), and use a private network.
- When a device disconnects, every key, touch contact and pen it was holding is released.
- Windows does not let an application send input to windows that run with higher rights. To control an application that runs as administrator, the host has to run as administrator as well.
- Touch and pen need Windows 10 version 1809 or later.

> Note: Pen and touch input on Windows is implemented in the host and has not been confirmed on every setup. A pen pressure curve editor is being built; this page describes the numeric curve.

## Related

- [Pen and S Pen](topic:pen)
- [Touch](topic:touch)
- [Keyboard](topic:keyboard)
