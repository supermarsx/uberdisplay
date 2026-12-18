# usb-accessory

Host side of UberDisplay's USB cable routes, as a standalone crate
(`usb_accessory`). The host app does not depend on it yet.

| Module | What it does |
|---|---|
| `aoa` | Accessory switch (requests 51/52/53) and identity strings over a `ControlPipe` trait |
| `discover` | Android devices on the bus: mode, serial, port, speed; hotplug; following a device across re-enumeration |
| `link` | Bulk IN/OUT as a splittable `Read + Write` duplex with the accessory transfer rules |
| `session` | Resync preamble, hello, heartbeat and bye; see `PROTOCOL.md` |
| `switcher` | Per-platform ways to send the switch |
| `driver_check` | Which drivers are in place on this machine |
| `tether` | USB tethering adapters and the tablet's address on them |
| `usb` | The system USB stack (`nusb`) behind the traits |

## Cable routes per platform

| Route | Windows | macOS | Linux |
|---|---|---|---|
| Accessory link (tablet already in accessory mode) | needs a WinUSB driver on the accessory interface | no setup | udev rule |
| Switch, USB debugging off | `kernel_filter`: needs the UberDisplay filter driver | `direct`: no setup | `direct`: udev rule |
| Switch, USB debugging on | `adb_interface`: no driver, but no adb server may be running | `direct` | `direct` |
| USB tethering (TCP over the cable) | built-in drivers | built-in for NCM/ECM; no RNDIS | built-in drivers |

A device is selected by serial number, and by port when known. The Google
ids `18D1:2D00/2D01` alone never select one, and a device without a serial
number is never switched.

### Windows

- `adb_interface` opens the tablet's adb interface through WinUSB. An adb
  server holds that interface exclusively; the back end reports the server's
  process id and stops there. It never stops adb.
- `kernel_filter` is a client for `pc/windows-usb-driver` (ABI 1.0,
  `IOCTL.md` there). ABI 1.0 has no call to store a preferred mode per
  device; `set_device_preferred_mode` returns `NotInAbi`.
- In accessory mode Windows binds no driver by itself. `driver_check` tells
  whether WinUSB is bound to the `2D00` node or to interface 0 of `2D01`.

### macOS

No driver and no permission setup. macOS has no kernel driver for Android's
MTP or accessory interfaces, so user mode can send the switch and open the
bulk pipes directly. A vendor-class device can come up unconfigured; the
link selects configuration 1 in that case. An app that already holds the
device (Android File Transfer, for example) can keep the accessory
interface busy; the open then fails with "in use by another program".
macOS has no RNDIS driver, so tethering works only with tablets that offer
NCM or ECM. None of this has been run on a Mac.

### Linux

Install `udev/60-uberdisplay-usb-accessory.rules` (instructions inside) and
replug. Without it, opening the device fails with a permission error and
`usbacc list` says which device node lacks access. A desktop MTP client
does not block the switch, which only uses endpoint 0. Not run on a Linux
machine.

## `usbacc`

```
cargo run --example usbacc -- list      # read-only
cargo run --example usbacc -- drivers   # read-only
cargo run --example usbacc -- tether    # read-only
cargo run --example usbacc -- switch <serial> --confirm   # CHANGES DEVICE STATE
cargo run --example usbacc -- echo <serial> --confirm     # CHANGES DEVICE STATE
```

`switch` puts the tablet into accessory mode; MTP and adb drop, and adb
forwards are lost. The tablet stays in that mode until it is replugged.
`echo` opens the accessory link of a tablet already in that mode, exchanges
the session preamble with the tablet app, sends the hello and then a bye.
Both refuse to run without `--confirm`.

## Tests

`cargo test` needs no hardware: the switch sequence runs against a mock
control pipe, the link against a simulated tablet (`link::sim`) that models
the 16 KiB read and the packet-boundary stall, and the driver client against
a software driver.
