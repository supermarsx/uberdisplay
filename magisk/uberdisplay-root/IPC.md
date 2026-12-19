# Root Module IPC Contract (Draft)

This module exposes a local Unix socket for the Android app to query root
capabilities and request privileged operations.

## Socket
- Path: `/data/local/tmp/uberdisplay/root.sock`
- Transport: Unix stream socket
- Permissions: owned by `root:root`, mode `0660`
- Client: Android app connects locally (no network exposure)

## Protocol
Line-oriented ASCII messages terminated by `\n`.

Handshake:
1) Client sends: `HELLO 1\n`
2) Server responds: `OK 1 caps=0x00000000\n`

Health:
- Client sends: `PING\n`
- Server responds: `PONG\n`

Capabilities:
- Client sends: `CAPS\n`
- Server responds: `CAPS 0x00000000\n`

Disconnect:
- Client sends: `BYE\n`
- Server closes the connection.

USB tethering (capability `0x00000010`):
- Client sends: `TETHER USB ON\n` or `TETHER USB OFF\n`, after the handshake.
- Server responds: `OK\n` when the system accepted the change, or `ERR <reason>\n`
  (one line, at most 200 bytes, no control characters).
- The server switches only USB tethering, the same switch as the system's
  "USB tethering" setting (for example `svc usb setFunctions rndis` / `svc usb
  setFunctions` on Android 9 and later, or `TetheringManager` from a privileged
  context). It never touches Wi-Fi hotspot, Bluetooth tethering, routes or
  firewall rules, and takes no other argument.
- A server without the capability answers `ERR unsupported\n`.
- The app sends this only on an explicit tap of "Turn on USB tethering" in
  Settings → Connection, which is shown only while "Use root module" is on and
  the handshake reported the capability bit.

## Capability Bits (draft)
- `0x00000001` input injection (low-latency)
- `0x00000002` usb/aoap tuning helpers
- `0x00000004` scheduler/perf tuning hooks
- `0x00000008` display pipeline hooks (device-specific)
- `0x00000010` USB tethering on/off (`TETHER USB ON|OFF`)

## Notes
- This is a stub contract and will evolve with the actual root daemon.
- The daemon in `common/bin/uberdisplay-rootd` is still a stub with no socket
  server and reports caps `0x00000000`, so the app does not offer the tethering
  action yet. The trust model is unchanged: the socket is `root:root 0660`, the
  app must be allowed to reach it, and every request is one fixed command.
- All operations must be explicitly gated in-app by a user setting.
