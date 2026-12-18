---
id: battery
title: Battery
section: System
order: 10
keywords: battery, battery saver, power, optimisation, optimization, sleeping apps, samsung, dim, 60 hz, background, stop listening, low battery warning, doze
platforms: android
links: android:settings/advanced = Open Advanced settings
---
A session keeps the screen on and decodes video, which uses power. The Battery settings limit that and control whether Android may stop the app in the background.

## Battery saver in the app

Settings, Advanced, **Battery**, **Battery saver**:

| Choice | The saver is on |
| --- | --- |
| Off | Never. |
| When the system battery saver is on | While the battery saver of Android is on. This is the default. |
| Below a battery level | At or below **Battery saver level** while not charging. The default level is 30 %. |
| Always | All the time. |

Charging switches the saver off for the choice Below a battery level. An unknown level never switches it on.

## What the saver does

| Setting | Default | Effect while the saver is on |
| --- | --- | --- |
| Limit refresh rate to 60 Hz while saving | On | Session screens ask the display for at most 60 Hz. |
| Dim an idle session screen while saving | On | After one minute without a touch or key, the session screen is dimmed. Any touch restores it. |

## Settings that apply all the time

| Setting | Default | Effect |
| --- | --- | --- |
| Keep the screen awake only while charging | Off | On battery, session screens follow the screen timeout of the system. Needs **Keep screen awake** in Display to be on. |
| Stop listening when no PC connects | Never | Stops listening after 5, 15, 30 or 60 minutes without a PC. Listening starts again when the app is opened again. |
| Low battery warning level | 15 % | Home shows a warning at or below this level while not charging. 0 switches it off. |

## System battery optimisation

Android may stop an app that runs in the background. **System battery optimisation** shows the state:

- **Not restricted**: the system lets UberDisplay keep running.
- **Restricted**: the system may stop listening or a session when the screen is off or the app is in the background. Tap the entry to open the system list, choose All apps, find UberDisplay and switch optimisation off.

## Samsung devices

Samsung devices can also put apps to sleep on their own. If UberDisplay stops in the background, open the system Settings, then Battery, then Background usage limits, and make sure UberDisplay is not under Sleeping apps or Deep sleeping apps.

## Battery now

**Battery now** shows the level, whether the device is charging, and whether the saver of the app is on.

## Related

- [Second screen: refresh rate](topic:second-screen#refresh-rate)
- [The device stops listening](topic:trouble-connection#the-device-stops-listening-in-the-background)
