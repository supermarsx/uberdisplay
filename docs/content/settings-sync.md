---
id: settings-sync
title: Settings sync
section: Host
order: 60
keywords: sync, settings sync, profile, profile sync, shared settings, separate settings, export, import, backup, restore, macro pad sync
platforms: both
links: android:settings/connection = Open Connection settings; host:/ = Open Devices
---
Settings sync copies a profile of settings between a device and the PC, so that every device that connects to the same PC has the same macro pad, keyboard and pen settings.

## What is synced

| Synced | Not synced |
| --- | --- |
| The macro pad | Connection settings: port, allowed PCs, approvals |
| The on-screen keyboard: layout, behaviour, size and position | Screen and video settings |
| Pen settings | The name and id of the device |
| Appearance | Pen tip offset and unused edges, which belong to one screen |
| | SonarPen settings |

## How it works

When a device connects, the device and the PC compare their copies. The newer one wins and is copied to the other side. The PC then passes it to the other devices that share settings.

## On the device

Settings, Connection, **The PCs and settings sync**:

| Item | Effect |
| --- | --- |
| Sync settings with this PC | On by default. Off: nothing is sent to the PC and nothing is taken from it. |
| Sync status | The last sync and its direction: sent to the PC, received from the PC, or already the same. |
| Sync now | Compares the settings with the copy of the PC now. |

## On the PC

In the settings of a device on the Devices view:

| Item | Effect |
| --- | --- |
| Sync settings with this device | Switches sync on or off for that device. |
| Share settings with my other devices | The device uses the one shared profile. This is the default. |
| Keep this device's settings separate | The PC stores a profile for this device alone and never mixes it with the shared one. |
| Sync now | Starts a sync. |

The Devices view shows the size, revision and source of the stored profile.

## Messages

| Message | Meaning |
| --- | --- |
| Sync with this device is switched off on the PC | Switch it on in the settings of the device on the host. |
| The app on this PC does not support settings sync | Update UberDisplay Host. |
| The settings on the PC come from a newer version of the app | Update the app on the device. |
| The settings from the PC arrived damaged | They were not applied. Sync again. |
| The PC refused this device's settings | The host did not accept the profile. See the event log on the host. |

## Export and import

Settings, Advanced, **Back up and reset** works without a PC:

- **Export settings** saves every setting and the macro pad to a file.
- **Import settings** reads such a file and shows what changes before anything is applied.
- **Reset all settings** puts every tab back to its defaults. It leaves the macro pad and the approved PCs alone.
