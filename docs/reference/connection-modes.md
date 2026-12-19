# Connection modes

Wiring and transport are separate choices: Wi-Fi and Ethernet carry IP
traffic; direct Android USB accessory mode does not. A USB-C Ethernet
adapter is Ethernet here, not direct USB accessory mode.

| Link | What exists now | Acceptance test |
| --- | --- | --- |
| Wi-Fi | The Windows host dials the Android viewer by IP over TCP. Android HEVC decode has passed a synthetic loopback test; that is not a physical Wi-Fi test. | Use separate host and viewer devices, verify Wi-Fi is the actual route, and check moving video, input, and reconnect. |
| Wired Ethernet | The same TCP path can route to a reachable Ethernet IP. No separate wired protocol is required. No physical Ethernet streaming test is recorded. | Give both ends reachable IP addresses, disable Wi-Fi on both ends, connect to the viewer's wired IP, check video and input, then unplug/reconnect. For a direct cable with no DHCP, configure both endpoints on the same subnet. |
| Direct USB (Android) | Android has accessory attach/permission scaffolding. The accessory listener currently only changes state; this is not a streaming implementation. | Use a known data cable with Wi-Fi and Ethernet off. Prove accessory enumeration, user permission, video/input, and clean detach/reconnect, with no ADB dependency. |
| Direct USB (iPhone/iPad) | Not implemented. Android Open Accessory is Android-specific. | Identify and validate an Apple-supported direct accessory path before advertising it. Ethernet through a compatible adapter uses the IP path instead. |

## LAN transport

The existing TCP path is an experimental **trusted-LAN only** option;
the protocol greeting is not peer authentication. Do not expose it to the
internet or treat an IP address as proof of identity.

The target is a paired QUIC-over-UDP option for both Wi-Fi and Ethernet,
with TCP kept for compatibility. Keep configuration, keyframe recovery
and input transitions reliable and ordered. Drop late video only where
the decoder can recover without showing stale or corrupt output.
A future Auto mode may fall back on UDP unavailability, never on a failed
identity check. Do not silently downgrade an authenticated session to
the current unpaired TCP protocol.

## Before calling a path supported

Record the build, physical link, active interface, codec, resolution,
first-frame delay, frame pacing, and whether input and reconnect worked.
An emulator loopback validates the decoder and packet flow, not a cable,
a Wi-Fi connection, an extended Windows display, or physical latency.

## Android SonarPen settings

In **Settings → SonarPen**, choose pressure sensitivity, touch-size filtering,
and an optional pen-only test surface. **Test and calibrate SonarPen** opens a
local pressure and shortcut-button preview. Microphone access is used only after
you explicitly start the test; leaving the screen stops it. The screen can open
the official SonarPen Calibrate app when installed. Microphone permission alone
does not indicate that a pen is connected.

Physical pen and adapter behavior still need hardware verification. The local
test sends no input to the host; Windows Ink and remote pen input are not supported.
