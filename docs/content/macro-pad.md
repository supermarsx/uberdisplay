---
id: macro-pad
title: Macro pad
section: Using the device
order: 30
keywords: macro, macro pad, shortcut buttons, stream deck, hotkeys, edit buttons, colour, shortcut syntax, ctrl+c, media keys
platforms: android
links: android:settings/input = Open Input settings
---
**Macro pad** is a grid of buttons. Tapping a button sends its keyboard shortcut to the PC.

## Using the pad

Open **Macro pad** from Home. The line at the top says "Connected. Tap a button to send it." when a PC is connected. Without a connection nothing is sent.

## Editing buttons

**Edit** switches the pad to editing.

- **Add button** creates a button.
- Tapping a button opens it for editing: **Label**, **Shortcut**, **Colour**, **Move earlier**, **Move later**, **Delete**, **Save**.
- A shortcut the app does not understand is refused with "Not a shortcut this app understands".

## Writing a shortcut

A shortcut is written the way it is said, with `+` between keys:

- `Ctrl+C`
- `Ctrl+Shift+Esc`
- `Win+Shift+S`

Several shortcuts in a row are separated by commas and sent in order: `Ctrl+C, Alt+Tab, Ctrl+V`.

| Kind | Names |
| --- | --- |
| Modifiers | Ctrl, Shift, Alt, AltGr, Win |
| Editing | Enter, Tab, Esc, Space, Backspace, Del, Ins |
| Navigation | Home, End, PgUp, PgDn, Up, Down, Left, Right |
| Other | PrtSc, Menu, Caps, letters, digits and function keys |
| Media | PlayPause, Next, Prev, Stop, Mute, VolUp, VolDown |

The plus key itself is written as the word `plus`.

## The starter set

A new pad has general shortcuts: Copy, Paste, Cut, Undo, Redo, Save, Select all, Find, Switch app, Desktop, Snip, Lock, and media keys. Settings, Input, **Restore the default buttons** replaces the pad with this set.

## Timing and size

| Setting | Default | Effect |
| --- | --- | --- |
| Button size | Medium | Small, Medium or Large. |
| Macro key hold (ms) | 25 | How long each shortcut is held down. Raise it if an application misses shortcuts. |
| Macro step gap (ms) | 35 | Pause between the steps of a shortcut with several steps. |

## On the PC

A macro is sent as key presses. It reaches Windows only when keyboard input is switched on in the Input view of the host.

## Sync

The macro pad is part of the settings profile and follows the user to every device that syncs with the same PC. See [Settings sync](topic:settings-sync).
