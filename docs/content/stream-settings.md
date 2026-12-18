---
id: stream-settings
title: Stream settings and choosing a screen
section: Host
order: 30
keywords: stream, codec, h264, h265, hevc, av1, vp9, quality, bitrate, frame rate, fps, keyframe, encoder, hardware encoder, session, start session, target display, choose screen, monitor, resolution
platforms: host
links: host:/display = Open Display & codec; host:/session = Open Session
---
The host captures one display, encodes it as video and sends it to the active device.

## Start and stop

- **Stream here** on a device in the Devices view starts a stream to that device with its settings.
- The **Session** view has **Start session** and **Stop session**. Stopping keeps the connection open.

The Session view shows the frame rate, bitrate, frames sent and acknowledged, queue depth, codec and the encoder in use.

## Stream defaults

**Display & codec**, **Stream defaults**. They apply when a session starts.

| Setting | Effect |
| --- | --- |
| Video encoder (codec) | The codec the host prefers. If the device or the PC does not support it, the best codec both support is used. |
| Quality (10 to 100) | Higher quality uses more bitrate. |
| Frame rate limit (fps) | The most frames per second the host sends. The default is 120. It is never more than the refresh rate of the captured display. |
| Keyframe interval (frames) | Shorter intervals recover faster after loss and use more bitrate. |
| Input mode | Shown on the host and sent to devices. |

**Save changes** stores them; **Reset defaults** restores the built-in values. A device can override any of them. See [Settings for each device](topic:per-device-settings#stream).

## Choosing the screen

**Display & codec**, **Display target**, **Target display** chooses the display a session captures. **Auto** uses the primary display.

Each device can also have a display of its own: **Display this device drives** in the settings of the device. That display is captured when the stream goes to the device, and its touch and pen land there.

To show an extra desktop area in place of a copy of an existing display, a virtual display is needed. See [Virtual display](topic:virtual-display).

## Size of the stream

The size is chosen in this order:

1. The **Stream size** set for the device.
2. The **Mode** saved for the device.
3. The size the device reports.
4. 2560 by 1600 when nothing is known.

## Codecs

The device reports which codecs it can decode and up to which size and frame rate. The host chooses the preferred codec when both sides support it. H.264 is the most widely supported and a good first choice when the picture does not appear. H.265 needs less bitrate for the same quality.

## Manual connection

The Session view has **Manual connection** for connecting by address or USB and asking for a custom stream size with **Connect and configure**. It is meant for testing; devices added on the Devices view do not need it.

> Note: A screen picker and failure handling for streams are being built on the host. Labels on these views may differ from this page.

## Related

- [Lag, stutter or low quality](topic:trouble-video#lag-or-stutter)
- [Black screen or no video](topic:trouble-video)
