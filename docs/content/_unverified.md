# Topics to re-check

Topics listed here describe a feature that was being built when the page was written.
Each was documented from the code as it stood. Files that start with an underscore are
not turned into help topics.

| Topic id | What needs re-checking |
| --- | --- |
| first-run-host | A first-run guide for the host was being built. The page describes the manual steps. Replace them, or add the guide, once it exists. |
| discovery | The device announces itself. The host stated "Tablets on Wi-Fi are not found automatically yet". Confirm that found devices appear under Available devices and remove the note. |
| pairing | The device side is complete. No host screen that shows the pairing code was found in `pc/app`. Confirm where the code is shown, its exact labels, and that the host connects after pairing. |
| usb-direct-accessory | The host reported the mode as "not available in this build" (`usbModeUnavailable`). The Windows filter driver (`pc/windows-usb-driver`) was unverified at runtime. Confirm the install steps, the host behaviour and remove the warnings when they no longer apply. |
| usb-overview | The comparison table and the "Which one to choose" list depend on the state of the accessory mode on the host. |
| usb-tethering | Written from the device code. Not confirmed that the host lists a tethered device without typing its address. |
| second-screen, settings-display | The movable Menu button was documented from `prefs_display.xml` (`cat_menu_button`) while it was being built. Re-check the gestures that bring the button back and the list of menu controls. |
| pen, settings-pen, pen-test | S Pen button mapping was documented from `prefs_pen.xml` and `strings_pen_buttons.xml` while it was being built. Re-check the hold choices, the click, double-click and long-press actions, and the Button events part of the pen test. |
| touchpad, settings-input | The Touchpad mode appeared while this documentation was written. Documented from `strings_touchpad.xml` and `prefs_input.xml`. Re-check the gestures, the screen controls (Keys, Help), where it is opened from on Home, and which host Input switch allows it. |
| remote-input | A pen pressure curve editor was being built on the host; the page describes the numeric curve (0.25 to 4). Pen and touch injection on Windows was not confirmed on hardware. |
| stream-settings | A screen picker and stream failure handling were being built on the host; labels of the Display & codec and Session views may have changed. |
| per-device-settings | Per-device settings were being extended; re-check the rows against `pc/app/components/DeviceSettings.tsx`. |
| virtual-display | The repository holds a driver starter, not a finished signed driver. Re-check the Driver view labels and the install flow. |
| diagnostics | Both diagnostics screens were new; re-check the section names and controls. |
| battery | New settings; re-check against `prefs_advanced.xml`. |
| permissions-privacy | Re-check the permission list against `PermissionList.kt` and the stored-data table after pairing and discovery land on the host. |
| allowed-pcs | The PCs screen was new; re-check its actions. The approval question is taken down after 30 seconds (`HostApprovals.ASK_TIMEOUT_MS`). |
| settings-connection, settings-display, settings-input, settings-pen, settings-advanced, settings-about | Written by hand from `res/xml/prefs_*.xml`. `npm run help` prints settings whose title does not appear in the matching page. |
| settings-host | Profiles and Defaults on the host Settings view were not saved by the host. Re-check once they are. |
| trouble-pen | The advice to select Windows Ink follows from how the host injects pen input (the Windows synthetic pointer API). Not confirmed in specific drawing applications. |
| trouble-video | "Orientation is stuck": what the stream does when the device is turned during a session was not confirmed. |
| keyboard-shortcuts | Only the Help shortcuts (F1, Ctrl+K, /, arrows, Enter, Esc) were added with this documentation. Re-check if the host gains other shortcuts. |
| settings-display (Picture, Test this screen, Touch feedback) | These settings appeared while the documentation was being written. The rows were taken from `prefs_display.xml` and the string resources; the behaviour during a session, the picture controls in the session menu (picture mode, local zoom, reset zoom) and the individual screen tests were not confirmed and are not described in second-screen. |
| Help itself (both apps) | The Help view on the host and the Help screen on the device were compiled and their search was tested, but neither was opened and looked at. |
