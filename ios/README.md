# Apple viewer protocol prototype

This Swift package is not yet a signed app or an iPhone/iPad build. The
portable parser and receipt handling are tested on Linux. The Apple-only
CoreMedia and Network adapters still need native type checking and runtime
testing; there is no working UI or hardware playback claim.

The first network smoke should be manual host-to-viewer TCP on a trusted
local network, with Windows H.264-only, no discovery and no port forwarding.
The draft listener selects one non-wildcard private IPv4 address and one
expected peer address, admits one connection at a time, and is not
automatically started. IPv4 admission is not authentication. Legacy Windows
sends an unpaired protocol; do not expose this listener or assume selecting
an IP permits use on a shared/untrusted LAN. Port and address matches must
be proven on an Apple runtime before connecting a physical device.

The caller supplies actual decoder admission on its serialized callback.
FrameDone only acknowledges decoder acceptance, not displayed pixels.
The caller must stop on backgrounding, closing the session, or user cancel.
Wi-Fi and supported wired Ethernet use the same local IP path. Direct Apple
USB, HEVC negotiation and optical latency are separate and unverified.
