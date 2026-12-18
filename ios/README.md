# Apple viewer protocol prototype

This Swift package is not yet a signed app or an iPhone/iPad build. The
portable parser and receipt handling are tested on Linux. Apple SDK CI builds this package and tests synthetic H.264 decoding in an
iPhone simulator. Network runtime behavior and physical-device playback remain
unverified. The separate local presentation prototype below is not an app or a hardware playback claim.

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

## Offline sample surface

`LocalH264SampleView` is an iOS-only UIKit view for a caller-supplied local
`H264Session.Sample`. It submits to `AVSampleBufferDisplayLayer` only when
the renderer is ready, and owns no additional frame queue. Feed one local
sample at a time: after `.retry`, retain that same sample and wait before
trying again; after `.needsIDR`, skip non-IDRs. Call `reset()` for a new
stream, stop, background, or decoder failure. The iOS 17+ flush must
complete before another IDR can be submitted.

The surface uses immediate display pacing because it has no synchronized
host timebase. Submission is not proof of decode or display. It sends no
protocol acknowledgments, does not construct or start the LAN listener,
and is not an end-to-end app. The standalone app/project, foreground lifecycle,
explicit pairing, iOS local network permission and simulator/device visual
validation are still separate work.
