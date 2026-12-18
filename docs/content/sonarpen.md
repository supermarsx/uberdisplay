---
id: sonarpen
title: SonarPen
section: Using the device
order: 60
keywords: sonarpen, sonar pen, microphone, headphone jack, audio, pressure, calibration, shortcut button, calibrate app
platforms: android
links: android:settings/pen = Open Pen settings; android:screen/sonarpen = Open the SonarPen test
---
A SonarPen is a pen that plugs into the headphone jack. It reports pressure as sound, so the app needs the microphone to read it.

## Using a SonarPen in sessions

1. Plug the SonarPen in.
2. Settings, Pen, **Use SonarPen in sessions**. Allow the microphone when asked.
3. Open Second screen.

While Second screen is open, the app listens through the microphone and turns touches from the pen into pen input with pressure. That input goes to the PC like the input of any other stylus. It is off by default.

The sound is processed on the device. It is not recorded and it is not sent anywhere.

## The button of the pen

**SonarPen button shortcut** holds a shortcut that is sent when the button of the pen is pressed. It uses the same syntax as the macro pad and is empty by default.

## Test and calibrate

**Test and calibrate SonarPen**, or **Set up** under Extras on Home, opens a local test.

- **Start test** opens the audio connection to the pen. The test stops when the screen is left.
- The screen shows the pressure as a percentage and counts presses of the shortcut button.
- The test area draws with the pressure of the pen.
- **Open official calibration app** opens the SonarPen Calibrate app when it is installed. The app reads the calibration that app saved.

Nothing drawn in the test is sent to the PC.

| Setting | Default | Effect in the test |
| --- | --- | --- |
| Test pressure sensitivity | 1 | The sensitivity used by the test. |
| Use touch size to reject accidental touches | On | Filters touches by their size. |
| Pen-only test surface | Off | Ignores touches that are not from the pen in the test area. |

## Messages in the test

| Message | Meaning |
| --- | --- |
| Waiting for the pen | No pen was heard. Check the connector and press the tip. |
| Calibrating | Follow the prompts and press the tip. |
| Pen detected | Draw, or press the shortcut button. |
| Could not open the pen audio connection | Check the connector and the microphone permission. |
| The pen SDK could not set audio volume | Check the audio settings of the device. |

## Limits

- Microphone permission alone does not show that a pen is connected. The status says so only once the pen has been heard.
- Calibration belongs to one device and is not synced to others.
- Behaviour with real pens and adapters has not been confirmed on every device.
