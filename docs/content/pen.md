---
id: pen
title: Pen and S Pen
section: Using the device
order: 50
keywords: pen, stylus, s pen, spen, pressure, tilt, hover, eraser, side button, barrel button, palm rejection, pressure curve, smoothing, offset, calibration, flick, air actions, wacom, usi
platforms: both
links: android:settings/pen = Open Pen settings; android:screen/pentest = Open Pen test; host:/input = Open Input
---
Any stylus that Android reports works on Second screen: the Samsung S Pen, USI pens and Wacom pens. No setup is needed. A SonarPen is described on [its own page](topic:sonarpen).

## What is sent

| Signal | Setting | Notes |
| --- | --- | --- |
| Position and pressure | Pen | Pressure is sent on a scale of 0 to 32767. |
| Hover | Hover | Moves the pointer of the PC while the pen is above the glass. |
| Tilt and rotation | Tilt and rotation | For brushes that use the angle of the pen. |
| Eraser end | Eraser end | Reported when the pen has one. |
| Side button | Side button while drawing | See below. |

## Pressure

Settings, Pen, **Pressure**:

| Setting | Default | Effect |
| --- | --- | --- |
| Pressure feel | Linear | Much softer, Softer, Linear, Firmer, Much firmer. Softer gives more pressure for a light touch. |
| Lightest touch (%) | 0 | Pressure below this counts as none. |
| Full pressure at (%) | 100 | Lower it to reach full pressure without pressing hard. |
| Pressure smoothing (%) | 0 | Evens out quick changes in pressure. |

The host has its own pressure settings, applied after those of the device. See [Remote input and safety](topic:remote-input#pen-settings-on-the-pc).

## Position

| Setting | Default | Effect |
| --- | --- | --- |
| Stroke smoothing (%) | 0 | Steadier lines, at the cost of a little lag. |
| Horizontal offset, Vertical offset | 0 | Moves where the pointer lands when it is off from the pen tip. |
| Unused edge, left and right (%) | 0 | Maps a smaller centre area of the device onto the whole PC screen. |
| Unused edge, top and bottom (%) | 0 | The same for the other direction. |

**Line up the tip** sets the offsets by tapping five crosshairs. See [Pen test and calibration](topic:pen-test).

## Side button

The side button has one set of assignments, used on Second screen. The Keyboard and Macro pad screens do not read it.

**Side button held while drawing**:

| Choice | Effect |
| --- | --- |
| Barrel button, passed to the PC | A right-click in most applications. This is the default. |
| Eraser | The tip erases while the button is held. |
| Pan or scroll | The pen drags as a finger. Needs touch input allowed on the PC. |
| Hold Ctrl, Hold Alt, Hold Shift | Holds that key while the button is held. |
| Hold Space | Pans in most drawing applications. |
| Nothing | The button is not used while drawing. |

**Click**, **double-click** and **long-press** of the side button while the pen hovers each have an action:

| Action | Effect |
| --- | --- |
| Nothing | No action. Long-press has this by default. |
| Right-click at the pen position | Sends a right-click through the barrel button. |
| Switch between pen and eraser | The pen acts as an eraser until switched back. |
| Show or hide the session menu | The same as the Menu button. |
| Show or hide the on-screen keyboard | The keyboard over the picture. |
| Rotate | Opens the orientation chooser. |
| Turn touch input on or off | Stops or resumes sending finger touches. |
| Undo, Redo | Sends Ctrl+Z or Ctrl+Y. |
| Run a macro from the macro pad | Runs the macro chosen under **Macro for** that gesture. |
| Send a key combination | Sends the text under **Key combination for** that gesture. Click and double-click have this by default, with no combination set. |

**Hold and flick** up, down, left and right each send a key combination. All are empty by default.

The connection carries pen, touch and keyboard input, not mouse buttons or a scroll wheel, so a middle-click is not offered.

Air Actions and the S Pen button used away from the screen need the S Pen Remote SDK from Samsung, which this app does not include. The side button is read while the pen hovers over or touches the screen. The pen test shows which button events the device reports.

## Palm rejection

With **Palm rejection** on, finger touches are ignored while the pen is near the screen. **Ignore touch after the pen (ms)** sets how long fingers and palm stay ignored after the pen leaves; the default is 400.

## On the PC

- Pen input reaches Windows only when pen input is switched on in the Input view of the host. It is off by default.
- There is one pen on the PC. It belongs to the device whose pen came into range first and stays with it until that pen leaves.
- Pressure in drawing applications needs an application that reads pen input from Windows Ink. See [Pen pressure does not work](topic:trouble-pen).

## Reset

Settings, Pen, **Reset pen settings** puts pressure, position and button settings back to their defaults.
