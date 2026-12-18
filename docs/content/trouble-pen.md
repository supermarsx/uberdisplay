---
id: trouble-pen
title: Pen, touch or keys do not work
section: Troubleshooting
order: 30
keywords: pen pressure not working, no pressure, drawing app, photoshop, krita, windows ink, wintab, touch not working, keys not working, keyboard not typing, wrong letters, offset, pointer beside tip, palm, input blocked, administrator
platforms: both
links: host:/input = Open Input; android:screen/pentest = Open Pen test; android:settings/pen = Open Pen settings
---
Input passes through four places: the device captures it, the device settings shape it, the host decides whether to apply it, and Windows delivers it to the application. Check them in that order.

## Nothing from the device reaches the PC

1. On the host, open **Input**. **Accept remote input** must be on, and the kind of input (Keyboard, Touch, Pen) must be on. All three kinds are off by default.
2. Check whether the device has a value of its own that switches the input off. Choose the device under **Settings to edit**.
3. On the device, Settings, Input: **Touch**, **Pen** and **Attached keyboard** must be on.
4. Look at **Injecting now** on the Input view. "Input blocked" with a message means Windows refused the input.

## Pen pressure does not work in a drawing application

1. Open the pen test on the device and draw. If **Pressure from pen** does not change, the pen or the device does not report pressure.
2. If **Pressure sent** does not change while **Pressure from pen** does, a Pen setting flattens it. Check **Lightest touch**, **Full pressure at** and **Pressure feel**, or use **Reset pen settings**.
3. On the host, Input view: **Pen** must be on and **Pressure** must be on. With Pressure off, every stroke is reported at one fixed pressure.
4. In the drawing application, choose **Windows Ink** as the pen input method. The host delivers the pen through the pointer input of Windows. An application set to WinTab does not receive pressure from it.
5. Check that the brush in the application is set to respond to pressure.
6. Pen input needs Windows 10 version 1809 or later.

## The pen draws without pressure, like a mouse

The pen kind is off on the host and the touch kind is on, or the application reads the pen as a mouse. Switch **Pen** on in the Input view and select Windows Ink in the application.

## The pointer lands beside the pen tip

Use **Line up the tip** in the pen test. See [Pen test and calibration](topic:pen-test#line-up-the-tip). If the error grows towards the edges, check that the stream has the same shape as the screen, and that **Unused edge** is 0.

## The palm draws, or touch stops working near the pen

- Turn **Palm rejection** on to ignore fingers while the pen is near the screen.
- If touch stays dead too long after lifting the pen, lower **Ignore touch after the pen (ms)** on the device and **Keep ignoring touch for (ms)** on the host.

## The side button does nothing

Check **Side button held while drawing**. With **Nothing**, the button is not sent while drawing. The pen test names the button events the device reports. The host setting **Barrel button acts as** can also ignore it.

## Touch does not work

- **Touch** must be on in the Input view of the host and in Settings, Input on the device.
- Touch needs Windows 10 version 1809 or later.
- All devices share ten touch contacts. With many fingers down on several devices, further fingers are ignored.

## Keys do not arrive

- **Keyboard** must be on in the Input view of the host.
- The line above the keys on the device must say "Connected. Keys are sent to the PC."
- A window that runs as administrator does not accept input from a host that runs with normal rights.

## Wrong letters appear

Keys are sent by position. The letters follow the keyboard language set in Windows, not the labels on the device. Set the keyboard language in Windows to the layout wanted.

## A macro is missed by an application

Raise **Macro key hold (ms)** and **Macro step gap (ms)** in Settings, Input.

## SonarPen is not detected

See the messages on the [SonarPen](topic:sonarpen#messages-in-the-test) page. The microphone must be allowed, and the pen must be plugged into the headphone jack or a suitable adapter.
