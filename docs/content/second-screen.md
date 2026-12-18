---
id: second-screen
title: Second screen
section: Using the device
order: 10
keywords: second screen, menu button, move menu, drag, snap, display, mirror, extend, menu, rotate, orientation, refresh rate, 120 hz, proportions, letterbox, fullscreen, pause, close, statistics
platforms: android
links: android:settings/display = Open Display settings
---
**Second screen** shows the picture the PC sends and sends touch and pen input back. Open it from Home.

## What the screen shows

| State | Meaning |
| --- | --- |
| Waiting for PC | The device listens and no PC is connected. The screen shows the address and port, or the USB instruction. |
| Connected | A PC is connected and has not started the stream. Start the session in the host. |
| Starting video | The stream was announced and the first picture has not arrived. |
| No video from the PC | Nothing has arrived for several seconds. Check that the session is still running in the host. |
| Video interrupted | Video arrives and cannot be shown yet. The device has asked the PC for a fresh picture. |
| Video decoder failed | The device could not start a decoder for the codec and size the PC chose. |
| Not listening | Listening was paused. **Resume** listens again. |

## Menu

The **Menu** button opens the control panel; **Hide** closes it. By default the panel is hidden when video starts.

| Control | What it does |
| --- | --- |
| Keyboard | Shows the on-screen keyboard over the picture. |
| Resize | Shown while the keyboard is open. Sets the width, height, opacity and position of the keyboard. |
| Rotate | Opens the orientation chooser. A long press goes back to following the device. |
| Pause / Resume | Stops or restarts listening without leaving the screen. |
| Shortcuts | Shows the action menu buttons. |
| Diagnostics | Opens the live diagnostics panel. |
| Help | Opens this page in the built-in documentation. |
| Close | Leaves the screen. |

With **Show connection details** on, the panel also shows decoder and connection information.

## Moving the Menu button

The Menu button starts at the top centre and can be moved.

- Hold the button, then drag it. With **Snap to edges** on, it moves to the nearest corner or edge midpoint when released. With it off, it stays where it is dropped.
- When it is not in use, the button fades or hides after a few seconds, depending on **When the Menu button is not in use**.
- A tap where the button sits, or a swipe in from its edge, brings back a faded or hidden button. So does a tap with three fingers, while no shortcut is assigned to the three-finger tap.
- Settings, Display, **Reset position** puts the button back at the top centre in both orientations.

See [Settings: Display](topic:settings-display#menu-button).

## Orientation

Orientation applies to Second screen, Keyboard and Macro pad together.

- **Follow the device** turns with the device.
- **Landscape**, **Portrait**, **Landscape, flipped** and **Portrait, flipped** lock the screen.

The Rotate button always names the mode in effect, for example "Rotate · locked landscape". If a lock disagrees with how the device is held when a session screen opens, the app says so.

## Refresh rate

With **High refresh rate** on, the session screens ask the display for its fastest refresh rate, 120 Hz where the device has it. This uses more battery. While the battery saver is active the request is limited to 60 Hz. The frame rate that arrives also depends on the frame rate limit of the host. See [Stream settings and choosing a screen](topic:stream-settings).

## Proportions

The picture keeps its proportions. When the shape of the stream differs from the shape of the screen, bars are added at the sides or at the top and bottom; the picture is never stretched. To fill the screen, set the stream size on the host to the size the device reports.

## Fullscreen and staying awake

- **Fullscreen** hides the status and navigation bars. Swipe from an edge to show them for a moment.
- **Keep screen awake** stops the device from sleeping during a session.

## When a PC starts streaming while another screen is open

With **Open Second screen when the PC starts streaming** on, the app opens Second screen by itself. With it off, the app asks first.

## Related

- [Touch](topic:touch)
- [Pen and S Pen](topic:pen)
- [Black screen or no video](topic:trouble-video)
