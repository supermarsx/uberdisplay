---
id: settings-pen
title: Settings: Pen
section: Settings reference
order: 40
keywords: pen settings, hover, tilt, eraser, palm rejection, pressure feel, lightest touch, full pressure, smoothing, offset, unused edge, side button, flick, sonarpen settings
platforms: android
links: android:settings/pen = Open Pen settings
---
The Pen tab holds the settings of the stylus and of a SonarPen.

## Stylus

| Setting | Default | What it does |
| --- | --- | --- |
| Test the pen | | Opens the pen test. |
| S Pen and other styluses | | Any stylus Android reports is supported, including the Samsung S Pen. |
| Hover | On | Moves the pointer of the PC while the pen is above the glass. |
| Tilt and rotation | On | Sends the angle of the pen for brushes that use it. |
| Eraser end | On | Reports the eraser when the pen has one. |
| Palm rejection | On | Ignores finger touches while the pen is near the screen. |
| Ignore touch after the pen (ms) | 400 | How long fingers and palm stay ignored after the pen leaves. 0 to 1500. Needs palm rejection. |

## Pressure

| Setting | Default | What it does |
| --- | --- | --- |
| Pressure feel | Linear | Much softer, Softer, Linear, Firmer or Much firmer. |
| Lightest touch (%) | 0 | Pressure below this counts as none. 0 to 60. |
| Full pressure at (%) | 100 | Lower it to reach full pressure without pressing hard. 40 to 100. |
| Pressure smoothing (%) | 0 | Evens out quick changes. 0 to 90. |

## Position and calibration

| Setting | Default | What it does |
| --- | --- | --- |
| Stroke smoothing (%) | 0 | Steadier lines, at the cost of a little lag. 0 to 90. |
| Horizontal offset | 0 | Moves where the pointer lands. -40 to 40. |
| Vertical offset | 0 | The same, up and down. -40 to 40. |
| Unused edge, left and right (%) | 0 | Maps a smaller centre area onto the whole PC screen. 0 to 40. |
| Unused edge, top and bottom (%) | 0 | The same for the other direction. 0 to 40. |
| Line up the tip | | Sets the offsets by tapping five crosshairs. |
| Reset pen settings | | Puts pressure, position and button settings back to their defaults. |

## Side button and gestures

| Setting | Default | What it does |
| --- | --- | --- |
| Side button held while drawing | Barrel button, passed to the PC | Barrel button, Eraser, Pan or scroll, Hold Ctrl, Hold Alt, Hold Shift, Hold Space, or Nothing. |
| Side-button click while hovering | Send a key combination | The action for a click. See [the list of actions](topic:pen#side-button). |
| Key combination for click | Empty | Used when the action is Send a key combination. |
| Macro for click | No macro chosen | Used when the action is Run a macro from the macro pad. |
| Side-button double-click while hovering | Send a key combination | The action for a double-click. |
| Key combination for double-click | Empty | Used when the action is Send a key combination. |
| Macro for double-click | No macro chosen | Used when the action is Run a macro from the macro pad. |
| Side-button long-press while hovering | Nothing | The action for a long-press. |
| Key combination for long-press | Empty | Used when the action is Send a key combination. |
| Macro for long-press | No macro chosen | Used when the action is Run a macro from the macro pad. |
| Hold and flick up | Empty | A key combination sent on a flick up with the button held. |
| Hold and flick down | Empty | The same for a flick down. |
| Hold and flick left | Empty | The same for a flick left. |
| Hold and flick right | Empty | The same for a flick right. |
| Side-button click time (ms) | 450 | A press shorter than this is a click. Holding the button still for this long is a long-press. 150 to 1000. |
| Side-button double-click time (ms) | 450 | A second click that starts within this time makes a double-click. 150 to 1000. |
| Flick distance (dp) | 48 | How far the pen must travel with the button held. 16 to 160. |
| Where these assignments apply | | The assignments are used on Second screen only. |
| Not possible without Samsung's S Pen Remote SDK | | Air Actions and the button used away from the screen are not available. |

## SonarPen

| Setting | Default | What it does |
| --- | --- | --- |
| SonarPen status | | Whether a pen has been heard. |
| Use SonarPen in sessions | Off | Listens through the microphone while the second screen is open and sends SonarPen pressure to the PC. |
| Test pressure sensitivity | 1 | Sensitivity used by the local test. |
| Use touch size to reject accidental touches | On | Applies in the SonarPen test. |
| Pen-only test surface | Off | Filters touches that are not from the pen in the test area. |
| SonarPen button shortcut | Empty | A shortcut sent when the button of the pen is pressed. |
| Test and calibrate SonarPen | | Opens the local test. |

## Related

- [Pen and S Pen](topic:pen)
- [SonarPen](topic:sonarpen)
- [Pen test and calibration](topic:pen-test)
