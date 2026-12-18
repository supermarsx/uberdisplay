---
id: settings-advanced
title: Settings: Advanced
section: Settings reference
order: 50
keywords: advanced settings, root module, magisk, battery settings, permissions, diagnostics, export settings, import settings, reset all settings, backup
platforms: android
links: android:settings/advanced = Open Advanced settings
---
The Advanced tab holds the root module, battery, permissions, diagnostics and backup.

## Root Module

| Setting | Default | What it does |
| --- | --- | --- |
| Use root module (optional) | Off | Uses the optional Magisk module when it is installed. The app works without it. |
| Root module status | | Whether the module was detected and can be reached. |

## Battery

| Setting | Default | What it does |
| --- | --- | --- |
| Battery now | | Level, charging state and whether the saver is on. |
| System battery optimisation | | Whether Android may stop the app in the background. Tap to open the system list. |
| Battery saver | When the system battery saver is on | Off, with the system saver, below a level, or always. |
| Battery saver level | 30 % | For Below a battery level. 5 to 80. |
| Limit refresh rate to 60 Hz while saving | On | Session screens ask for at most 60 Hz while the saver is on. |
| Dim an idle session screen while saving | On | Dims after one minute without a touch or key. |
| Keep the screen awake only while charging | Off | On battery, session screens follow the system screen timeout. |
| Stop listening when no PC connects | Never | Never, or after 5, 15, 30 or 60 minutes. |
| Low battery warning level | 15 % | Home warns at or below this level. 0 switches it off. |
| Sleeping apps on Samsung devices | | How to keep the system from putting the app to sleep. |

See [Battery](topic:battery).

## Permissions

| Setting | What it does |
| --- | --- |
| Permissions | What the app may use on the device, the state of each, and where to change it. See [Permissions and privacy](topic:permissions-privacy). |

## Diagnostics

| Setting | Default | What it does |
| --- | --- | --- |
| Enable diagnostics | On | Records events and writes them to the system log. |
| Open diagnostics | | Live state with an event log and a report to copy or share. |
| Display and decoder report | | The display modes and video decoders of the device. |
| Connection status colors | | Grey: not listening. Amber: waiting for the PC. Green: connected. |

See [Diagnostics and reports](topic:diagnostics).

## Back up and reset

| Setting | What it does |
| --- | --- |
| Export settings | Saves every setting and the macro pad to a file. |
| Import settings | Reads a file exported from UberDisplay. Shows what changes before anything is applied. |
| Reset all settings | Every tab back to its defaults. Leaves the macro pad and approved PCs alone. |
