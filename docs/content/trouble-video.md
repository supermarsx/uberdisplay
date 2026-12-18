---
id: trouble-video
title: Black screen, no video or lag
section: Troubleshooting
order: 20
keywords: black screen, no video, no picture, frozen, stale, lag, latency, stutter, slow, low quality, blurry, decoder failed, codec, orientation stuck, rotate, wrong orientation, bars, stretched
platforms: both
links: host:/session = Open Session; host:/display = Open Display & codec; android:settings/display = Open Display settings
---
Find the symptom below.

## Connected, and the screen stays black

1. Check that a stream is running. The device shows "Connected" until the host starts the session. Choose **Stream here** on the device row or **Start session** in the Session view.
2. Check that the device is the **active** device. The picture goes to one device at a time.
3. Check the display that is captured. A display that is switched off, or a virtual display with nothing on it, gives a black picture. Move a window onto it.
4. Try H.264 as the codec. It is the most widely supported.
5. Run the loopback stream check in the Diagnostics view of the host. If it fails, the problem is on the PC.

## "No video from the PC"

Nothing has arrived for several seconds. The session was stopped, the host is no longer running, or the connection is down. Check the Session view on the host.

## "Video interrupted"

Video arrives and the device cannot show it yet. The device has asked the PC for a fresh picture, which normally fixes it within a moment. If it repeats, set a shorter **Keyframe interval** on the host or lower the quality.

## "Video decoder failed"

The device could not start a decoder for the codec and size the PC chose.

- Choose another codec, starting with H.264.
- Lower the stream size. Settings, Display, **Video decoders** on the device lists the largest size and frame rate of each decoder.
- Turn **Low-latency decoding** off and start the session again.

## Lag or stutter

| Check | Where |
| --- | --- |
| Use a cable or a 5 GHz network in place of crowded 2.4 GHz Wi-Fi. | |
| Lower **Quality** to lower the bitrate. | Display & codec |
| Lower the **Frame rate limit** when the PC cannot encode fast enough. | Display & codec |
| Lower the stream size. | Settings of the device on the host |
| Use a hardware encoder. The Session view names the encoder in use. | Encoder, in the settings of the device |
| Turn **High refresh rate** on to show more than 60 frames per second. | Settings, Display on the device |
| Check whether the battery saver limits the screen to 60 Hz. | Settings, Advanced, Battery |
| Turn **Low-latency decoding** off if the picture stutters with it on. | Settings, Display |

In the Diagnostics view of the host, a queue depth that stays high points to the connection; a high encode time points to the PC; a high time from frame to acknowledgement with a low encode time points to the network or the device.

## Input feels delayed

- Keep **Send immediately (TCP no-delay)** on.
- Set **Send interval** to 1 or 2 ms.
- Turn **Stroke smoothing** and **Pressure smoothing** down; both add delay.

## The picture is blurry or blocky

Raise **Quality**, or set the stream size to the size the device reports so that the picture is not scaled.

## Bars at the sides of the picture

The stream has a different shape than the screen. The picture keeps its proportions and is not stretched. Set the stream size on the host to the size the device reports, or turn the device.

## Orientation is stuck

- The Rotate button in the menu names the mode in effect. "Rotate · locked landscape" means a lock is set. Tap it to choose **Follow the device**, or press it for a long time.
- The same setting is Settings, Display, **Orientation**. It applies to Second screen, Keyboard and Macro pad together.
- With **Follow the device**, the rotation lock of Android itself still applies. Check the auto-rotate switch in the quick settings of the device.
- If the picture does not take the new shape after turning the device, stop and start the stream on the host.

## The screen dims or sleeps during a session

- Turn **Keep screen awake** on.
- **Keep the screen awake only while charging** lets the screen sleep on battery.
- **Dim an idle session screen while saving** dims the screen after one minute while the battery saver is on.
