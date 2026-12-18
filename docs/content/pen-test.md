---
id: pen-test
title: Pen test and calibration
section: Using the device
order: 70
keywords: pen test, calibrate, calibration, line up the tip, crosshair, tip offset, readout, pressure readout, tilt readout, test drawing
platforms: android
links: android:screen/pentest = Open Pen test; android:settings/pen = Open Pen settings
---
The pen test is a drawing area on the device that applies the Pen settings exactly as a PC would receive them. It needs no connection.

## Open it

Settings, Pen, **Test the pen**, or the Pen step of the setup guide.

## What it shows

Draw to see pressure as line width. The readout lists:

| Item | Meaning |
| --- | --- |
| Tool | Pen, Eraser end, Finger or Mouse, and whether it is touching, hovering or away. |
| Pressure from pen | The pressure the pen reports, as a percentage. |
| Pressure sent | The pressure after the Pen settings, as a percentage and on the scale of 0 to 32767. |
| Tilt and Direction | The angle of the pen in degrees. |
| Buttons | None, side button or second button. |
| Position sent | The position as the PC receives it. |

If **Pressure from pen** changes and **Pressure sent** does not, a Pen setting is flattening it. If neither changes, the pen or the device does not report pressure.

The **Button events** part names the action assigned to each button gesture as it is recognised. The actions are named there and not run; they run on Second screen.

**Clear drawing** empties the area. **Open pen settings** goes to Settings, Pen.

## Line up the tip

Use this when the pointer lands beside the pen tip.

1. Choose **Line up the tip**.
2. Tap the centre of each gold crosshair with the pen held the usual way. There are five.
3. The app works out the mean error and stores it as the horizontal and vertical offset. It shows "Tip offset saved".

**Reset tip offset** sets both offsets back to zero. **Cancel lining up** leaves without changing anything.

The offsets belong to one device and are not synced to others.

## Related

- [Pen and S Pen](topic:pen)
- [Pen pressure does not work](topic:trouble-pen)
