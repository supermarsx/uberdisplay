---
id: diagnostics
title: Diagnostics and reports
section: System
order: 30
keywords: diagnostics, report, event log, logs, copy report, share report, redact, private data, self-test, loopback, statistics, decoder report, support
platforms: both
links: host:/diagnostics = Open Diagnostics; android:screen/diagnostics = Open Diagnostics
---
Both apps show their live state, keep an event log, and produce a text report for problem reports.

## On the device

Settings, Advanced, **Open diagnostics**, or **Diagnostics** in the menu of Second screen.

The screen shows the state of the connection, USB, video, display, input and sync, followed by the event log.

| Control | Effect |
| --- | --- |
| Include addresses and ids | Off: IP addresses, ids and the device name are replaced by placeholders such as `<addr-1>`, on the screen and in the report. On: they are shown. |
| Copy report | Copies the report as text. |
| Share report | Passes the report to another app. |

Related entries in Settings, Advanced:

- **Enable diagnostics** (on by default) records events and writes them to the system log.
- **Display and decoder report** lists the display modes and video decoders of the device.
- **Connection status colors**: grey is not listening, amber is waiting for the PC, green is connected.

Settings, Connection, **Live status** shows the port, the last PC address, packet counts and the outbox, with **Restart listener** and **Reset TCP counters**.

## On the PC

The **Diagnostics** view has five parts.

| Part | Contents |
| --- | --- |
| Host | App version, protocol, operating system, adb, USB detection, virtual display driver, encoder, capture source and stream statistics. |
| Devices | One section per saved device: route, address, USB state, forwarded port, handshake and codec, capabilities, display, decoders, frames, delays, input packets, sync and reconnects. |
| Event log | The last 1000 events of this run, newest first, kept in memory. Filters: **Host only**, **Warnings and errors**. |
| Report | Everything on the view as plain text, to copy or save. |
| Self-tests | **Run loopback stream check** and **Refresh USB discovery**. |

## Private data in the host report

**Replace private data** replaces serial numbers, addresses, device ids, device names and user folders with labels. With it off, the report contains those values as they are, and the view says so.

## Self-tests on the PC

- **Run loopback stream check** sets up a session with a test picture, encodes it and sends it to a stand-in device on the PC. It takes a few seconds and uses no real device. It shows whether capture, encoding and the protocol work on this PC.
- **Refresh USB discovery** looks for USB devices now and shows what adb reports.

Neither test sends input or changes a connection.

## Useful numbers

| Number | Meaning |
| --- | --- |
| Frames sent and acknowledged | A growing gap means the device is not keeping up. |
| Frame to acknowledgement | The time from sending a frame to the confirmation of the device. It includes network, decoding and display. |
| Queue depth | Frames waiting to be sent. A depth that stays high points to a slow connection. |
| Keyframes requested | How often the device asked for a fresh picture after a problem. |
| Capture and encode time | The time the PC needs per frame. |

## Reporting a problem

Include the report of both sides, the versions, the kind of connection, the codec and the steps that lead to the problem. Leave the replacement of private data on.
