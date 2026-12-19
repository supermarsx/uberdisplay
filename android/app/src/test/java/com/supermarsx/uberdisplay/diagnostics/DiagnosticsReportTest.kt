package com.supermarsx.uberdisplay.diagnostics

import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.media.DecoderStatus
import com.supermarsx.uberdisplay.media.DeviceDisplay
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.KnownHosts
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.TimeZone

class DiagnosticsReportTest {
    private val utc = TimeZone.getTimeZone("UTC")
    private val deviceId = "0123456789abcdef0123456789abcdef"

    // 2026-12-18 10:00:00 UTC.
    private val now = 1_797_588_000_000L

    private val playing = DecoderStatus(
        codecId = CodecConstants.CODEC_ID_H265,
        mimeType = "video/hevc",
        width = 2560,
        height = 1600,
        surfaceBound = true,
        decoderStarted = true,
        decoderName = "c2.qti.hevc.decoder",
        hardware = true,
        outputWidth = 2560,
        outputHeight = 1600,
        framesReceived = 1200,
        framesDecoded = 1190,
        framesRendered = 1180,
        framesDropped = 4,
        framesSkipped = 10,
        fps = 59.94f,
        keyframeRequests = 2,
        pictureShown = true,
        msSinceDecoderStart = 20_000,
        msSinceLastFrame = 12,
        msSinceLastPicture = 15,
        firstPictureMs = 183
    )

    private val display = DeviceDisplay.Snapshot(
        current = DeviceDisplay.Mode(2560, 1600, 120f),
        modes = listOf(DeviceDisplay.Mode(2560, 1600, 120f), DeviceDisplay.Mode(2560, 1600, 60f)),
        densityDpi = 274,
        hdrMask = 0,
        codecs = listOf(
            Packet.DisplayCodec(
                codecId = CodecConstants.CODEC_ID_H264, hardware = true,
                maxWidth = 4096, maxHeight = 2304, maxFpsAtMax = 120
            )
        )
    )

    private fun snapshot(
        transport: DiagnosticsReport.Transport = DiagnosticsReport.Transport(
            usbMode = false,
            usbKind = "adb",
            configuredPort = 1445,
            listenerState = "LISTENING",
            listenerPort = 1445,
            linked = true,
            linkTransport = "tcp",
            lastHost = "192.168.1.20",
            connections = 3,
            rejected = 1,
            lastConnectionAtMs = now - 60_000,
            bytesIn = 5_242_880,
            bytesOut = 900,
            packetsIn = 4321,
            packetsOut = 77,
            outboxQueued = 2,
            lastDisconnectReason = "the PC closed the connection",
            lastDisconnectAtMs = now - 120_000,
            interfaces = listOf(
                DiagnosticsReport.Iface("rndis0", true, listOf("192.168.42.129"), tether = true),
                DiagnosticsReport.Iface("wlan0", true, listOf("192.168.1.50", "fe80::1c2b:3aff:fe4d:5e6f%wlan0"))
            ),
            offeredAddresses = listOf("192.168.1.50")
        ),
        usb: DiagnosticsReport.Usb = DiagnosticsReport.Usb(cable = true),
        video: DecoderStatus = playing,
        display: DeviceDisplay.Snapshot? = this.display,
        events: List<Diagnostics.Event> = emptyList(),
        recording: Boolean = true
    ) = DiagnosticsReport.Snapshot(
        generatedAtMs = now,
        app = DiagnosticsReport.App(
            versionName = "0.26.1", versionCode = 2601, buildType = "debug", androidRelease = "14",
            sdk = 34, manufacturer = "samsung", model = "SM-X910", deviceName = "Desk Tablet", deviceId = deviceId
        ),
        transport = transport,
        usb = usb,
        video = DiagnosticsReport.Video(video),
        display = display,
        input = DiagnosticsReport.Input(
            touchPackets = 10, penPackets = 20, keyPackets = 30, toolsSeen = listOf("finger", "stylus")
        ),
        sync = DiagnosticsReport.Sync(
            enabled = true, connected = true, hostSyncs = true, state = "SENT", stateAtMs = now - 5_000,
            lastKind = "sent", lastAtMs = now - 5_000,
            hosts = listOf(KnownHosts.Host("192.168.1.20", now - 60_000), KnownHosts.Host("127.0.0.1", now - 90_000))
        ),
        events = events,
        recording = recording
    )

    private fun section(snapshot: DiagnosticsReport.Snapshot, title: String, redactor: Redactor? = null): String =
        DiagnosticsReport.sections(snapshot, redactor, utc).first { it.title.startsWith(title) }.text

    @Test
    fun sectionsComeInAFixedOrder() {
        assertEquals(
            listOf("Transport", "USB", "Video", "Display", "Input", "Sync", "App", "Event log (oldest first)"),
            DiagnosticsReport.sections(snapshot(), zone = utc).map { it.title }
        )
    }

    @Test
    fun transportSaysModeListenerHostAndCounters() {
        val text = section(snapshot(), "Transport")
        assertTrue(text, text.contains("Mode: Wi-Fi"))
        assertTrue(text, text.contains("USB mode: USB debugging (adb forward) (not in use while Wi-Fi is chosen)"))
        assertTrue(text, text.contains("Listener: Listening on port 1445"))
        assertTrue(text, text.contains("Host: Connected to 192.168.1.20 over TCP"))
        assertTrue(text, text.contains("  rndis0 (up, USB tether): 192.168.42.129"))
        assertTrue(text, text.contains("  wlan0 (up): 192.168.1.50, fe80::1c2b:3aff:fe4d:5e6f%wlan0"))
        assertTrue(text, text.contains("Connections since the app started: 3 accepted, 1 turned away"))
        assertTrue(text, text.contains("Last connection: 2026-12-18 09:59:00"))
        assertTrue(text, text.contains("Received: 5,242,880 bytes (5.0 MB) in 4,321 packets"))
        assertTrue(text, text.contains("Sent: 900 bytes in 77 packets; 2 queued"))
        assertTrue(text, text.contains("Last disconnect: the PC closed the connection (2026-12-18 09:58:00)"))
    }

    @Test
    fun transportWhenNothingIsRunning() {
        val text = section(
            snapshot(transport = DiagnosticsReport.Transport(usbMode = true, usbKind = "accessory", configuredPort = 1500)),
            "Transport"
        )
        assertTrue(text, text.contains("Mode: USB cable"))
        assertTrue(text, text.contains("USB mode: Direct USB (accessory)\n"))
        assertTrue(text, text.contains("Listener: Not listening (configured port 1500)"))
        assertTrue(text, text.contains("Host: Not connected\n"))
        assertTrue(text, text.contains("Interfaces: none found"))
        assertTrue(text, text.contains("Addresses offered to the PC: none"))
        assertTrue(text, text.contains("Last connection: none"))
        assertTrue(text, text.contains("Last disconnect: none"))
    }

    @Test
    fun usbListsEachDebuggingSignal() {
        val text = section(
            snapshot(
                usb = DiagnosticsReport.Usb(
                    cable = true, debugSetting = false, debugUsbFunction = true, debugService = true,
                    debugBroadcast = false, usbFunctions = "mtp,adb", accessoryAttached = true,
                    accessoryAwaitingPermission = true, accessoryError = "open failed",
                    tetherInterface = "rndis0", tetherAddress = "192.168.42.129"
                )
            ),
            "USB"
        )
        assertTrue(text, text.contains("Cable to a computer: yes"))
        assertTrue(text, text.contains("USB debugging: on (at least one signal says yes)"))
        assertTrue(text, text.contains("  System setting: no"))
        assertTrue(text, text.contains("  USB function list contains adb: yes (mtp,adb)"))
        assertTrue(text, text.contains("  Debugging service running: yes"))
        assertTrue(text, text.contains("  USB state broadcast: no"))
        assertTrue(text, text.contains("  Attached by a PC: yes"))
        assertTrue(text, text.contains("  Permission: the system question is on screen"))
        assertTrue(text, text.contains("  Link open: no"))
        assertTrue(text, text.contains("  Last error: open failed"))
        assertTrue(text, text.contains("USB tethering: on, interface rndis0, address 192.168.42.129"))
    }

    @Test
    fun usbWithNothingDetected() {
        val text = section(snapshot(usb = DiagnosticsReport.Usb(cable = false, accessorySupported = false)), "USB")
        assertTrue(text, text.contains("Cable to a computer: no"))
        assertTrue(text, text.contains("USB debugging: off (no signal says yes)"))
        assertTrue(text, text.contains("(list not readable)"))
        assertTrue(text, text.contains("Direct USB (accessory): not supported by this device"))
        assertTrue(text, text.contains("USB tethering: off"))
    }

    @Test
    fun videoWhilePlaying() {
        val text = section(snapshot(), "Video")
        assertTrue(text, text.contains("State: Showing video"))
        assertTrue(text, text.contains("Codec: H.265 (video/hevc)"))
        assertTrue(text, text.contains("Decoder: c2.qti.hevc.decoder (hardware)"))
        assertTrue(text, text.contains("Configured size: 2560x1600"))
        assertTrue(text, text.contains("Output size: 2560x1600"))
        assertTrue(text, text.contains("Frames: 1200 received, 1190 decoded, 1180 shown, 4 dropped, 10 skipped"))
        assertTrue(text, text.contains("Frame rate: 59.9 fps"))
        assertTrue(text, text.contains("Keyframe requests: 2\n"))
        assertTrue(text, text.contains("Time to first picture: 183 ms"))
        assertTrue(text, text.contains("Last decoder error: none"))
    }

    @Test
    fun videoWithoutAStream() {
        val idle = DecoderStatus(CodecConstants.CODEC_ID_H264, "video/avc", 0, 0, surfaceBound = false)
        val text = section(snapshot(video = idle), "Video")
        assertTrue(text, text.contains("State: No stream configured"))
        assertTrue(text, text.contains("Codec: none configured"))
        assertTrue(text, text.contains("Decoder: not running (no session screen is showing video)"))
        assertTrue(text, text.contains("Output size: not reported yet"))
        assertTrue(text, text.contains("Time to first picture: no picture yet"))
    }

    @Test
    fun videoStallIsNamed() {
        val stalled = playing.copy(msSinceLastFrame = 7_300, awaitingKeyframe = true, lastError = "decoder_input_full")
        val text = section(snapshot(video = stalled), "Video")
        assertTrue(text, text.contains("State: Stalled: nothing received for 7 s"))
        assertTrue(text, text.contains("Keyframe requests: 2 (waiting for a keyframe now)"))
        assertTrue(text, text.contains("Last decoder error: decoder_input_full"))
    }

    @Test
    fun displayListsModesAndDecoders() {
        val text = section(snapshot(), "Display")
        assertTrue(text, text.contains("Current mode: 2560x1600 at 120 Hz"))
        assertTrue(text, text.contains("Largest mode: 2560x1600; highest refresh rate: 120 Hz"))
        assertTrue(text, text.contains("Density: 274 dpi"))
        assertTrue(text, text.contains("HDR: none"))
        assertTrue(text, text.contains("  H.264: hardware, up to 4096x2304 at 120 fps"))
        assertTrue(text, text.contains("Modes (2):"))
        assertTrue(text, text.contains("  2560x1600 at 60 Hz"))
    }

    @Test
    fun displayNotProbedYet() {
        assertEquals("Reading the display", section(snapshot(display = null), "Display"))
    }

    @Test
    fun inputSyncAndApp() {
        val input = section(snapshot(), "Input")
        assertTrue(input, input.contains("Packets sent since the app started: 10 touch, 20 pen, 30 key"))
        assertTrue(input, input.contains("Pointer types seen: finger, stylus"))
        assertTrue(input, input.contains("SonarPen: off in Settings"))

        val sync = section(snapshot(), "Sync")
        assertTrue(sync, sync.contains("Settings sync: on"))
        assertTrue(sync, sync.contains("PC connected: yes; the PC supports sync"))
        assertTrue(sync, sync.contains("Last step: SENT at 2026-12-18 09:59:55"))
        assertTrue(sync, sync.contains("Last completed sync: this device sent its settings at 2026-12-18 09:59:55"))
        assertTrue(sync, sync.contains("PCs seen (2):"))
        assertTrue(sync, sync.contains("  192.168.1.20, last connected 2026-12-18 09:59:00"))
        assertTrue(sync, sync.contains("  127.0.0.1 (over USB), last connected"))

        val app = section(snapshot(), "App")
        assertTrue(app, app.contains("Version: 0.26.1 (build 2601)"))
        assertTrue(app, app.contains("Build type: debug"))
        assertTrue(app, app.contains("Android: 14 (API 34)"))
        assertTrue(app, app.contains("Model: samsung SM-X910"))
        assertTrue(app, app.contains("Device name: Desk Tablet"))
        assertTrue(app, app.contains("Device id: $deviceId"))
    }

    @Test
    fun eventLogInBothOrders() {
        val events = listOf(
            Diagnostics.Event(now, Diagnostics.Severity.INFO, "tcp_handshake version=4"),
            Diagnostics.Event(now + 1_250, Diagnostics.Severity.ERROR, "tcp_session_ended IOException: reset")
        )
        val oldestFirst = DiagnosticsReport.sections(snapshot(events = events), zone = utc).last()
        assertEquals(
            listOf("10:00:00.000 INFO  tcp_handshake version=4", "10:00:01.250 ERROR tcp_session_ended IOException: reset"),
            oldestFirst.lines
        )
        val newestFirst = DiagnosticsReport.sections(snapshot(events = events), zone = utc, newestFirst = true).last()
        assertEquals("Event log (newest first)", newestFirst.title)
        assertEquals(oldestFirst.lines.reversed(), newestFirst.lines)
    }

    @Test
    fun eventLogWhenEmptyOrOff() {
        assertEquals("No events recorded yet.", section(snapshot(), "Event log"))
        val off = section(snapshot(recording = false), "Event log")
        assertTrue(off, off.startsWith("Recording is off."))
    }

    @Test
    fun fullTextHasHeaderAndEverySection() {
        val text = DiagnosticsReport.text(snapshot(), null, utc)
        assertTrue(text, text.startsWith("UberDisplay diagnostics report\nGenerated: 2026-12-18 10:00:00\n"))
        assertTrue(text, text.contains("Addresses and ids: included"))
        for (title in listOf("Transport", "USB", "Video", "Display", "Input", "Sync", "App", "Event log (oldest first)")) {
            assertTrue(title, text.contains("\n== $title ==\n"))
        }
    }

    @Test
    fun redactedReportHidesAddressesIdsAndTheName() {
        val events = listOf(
            Diagnostics.Event(now, Diagnostics.Severity.INFO, "host 192.168.1.20 connected to Desk Tablet")
        )
        val snapshot = snapshot(events = events)
        val text = DiagnosticsReport.text(snapshot, DiagnosticsReport.redactorFor(snapshot.app), utc)

        assertTrue(text, text.contains("Addresses and ids: replaced by placeholders"))
        for (secret in listOf("192.168.1.20", "192.168.1.50", "192.168.42.129", "fe80::1c2b", deviceId, "Desk Tablet")) {
            assertFalse(secret, text.contains(secret))
        }
        // The same host is the same placeholder in the transport, sync and event log sections.
        val host = Regex("Host: Connected to (<addr-\\d+>) over TCP").find(text)!!.groupValues[1]
        assertTrue(text, text.contains("  $host, last connected"))
        assertTrue(text, text.contains("host $host connected to <name-1>"))
        assertTrue(text, text.contains("Device name: <name-1>"))
        assertTrue(text, text.contains("Device id: <id-1>"))
        // What says how things are, not who, is still there.
        assertTrue(text, text.contains("Listener: Listening on port 1445"))
        assertTrue(text, text.contains("Version: 0.26.1 (build 2601)"))
        assertTrue(text, text.contains("Configured size: 2560x1600"))
        assertTrue(text, text.contains("Decoder: c2.qti.hevc.decoder (hardware)"))
        assertTrue(text, text.contains("  127.0.0.1 (over USB)"))
        assertTrue(text, text.contains("%wlan0"))
        assertTrue(text, text.contains("Generated: 2026-12-18 10:00:00"))
        assertTrue(text, text.contains("10:00:00.000 INFO "))
    }

    @Test
    fun unredactedAndRedactedReportsDifferOnlyInTheSecrets() {
        val snapshot = snapshot()
        val plain = DiagnosticsReport.text(snapshot, null, utc).lines()
        val redacted = DiagnosticsReport.text(snapshot, DiagnosticsReport.redactorFor(snapshot.app), utc).lines()
        assertEquals(plain.size, redacted.size)
        val changed = plain.indices.filter { plain[it] != redacted[it] }.map { plain[it] }
        assertTrue(changed.toString(), changed.all { line ->
            line.contains("192.168.") || line.contains(deviceId) || line.contains("Desk Tablet") ||
                line.startsWith("Addresses and ids")
        })
    }

    @Test
    fun screenTestSectionOnlyWhenTheTestWasUsed() {
        // Not used: the report is as it was, with no section and no line about it.
        val without = DiagnosticsReport.text(snapshot(), null, utc)
        assertFalse(without, without.contains("Screen test"))

        val summary = com.supermarsx.uberdisplay.screentest.ScreenTestSummary(
            patternsViewed = 9,
            patternsAvailable = 23,
            refresh = listOf(
                com.supermarsx.uberdisplay.screentest.RefreshResult(120f, 119.8f, 2400, 3, 8.6f)
            ),
            maxContacts = 10,
            touchSampleHz = 240f
        )
        val used = snapshot().copy(screenTest = summary)
        assertEquals(
            listOf("Transport", "USB", "Video", "Display", "Input", "Sync", "App", "Screen test", "Event log (oldest first)"),
            DiagnosticsReport.sections(used, zone = utc).map { it.title }
        )
        val text = section(used, "Screen test")
        assertTrue(text, text.contains("Patterns viewed: 9 of 23"))
        assertTrue(
            text,
            text.contains("Refresh: the 120 Hz mode delivered 119.8 Hz over 2400 frames, 3 dropped, 99% of frames within 8.6 ms")
        )
        assertTrue(text, text.contains("Touch contacts at once: 10"))
        assertTrue(text, text.contains("Touch sample rate: about 240 per second"))
        assertTrue(text, text.contains("Local decode test: not run"))
        // Nothing in it is an address or an id: redacting leaves it alone.
        assertEquals(text, section(used, "Screen test", DiagnosticsReport.redactorFor(used.app)))
        assertTrue(DiagnosticsReport.text(used, null, utc).contains("\n== Screen test ==\n"))
    }

    @Test
    fun byteCounts() {
        assertEquals("0 bytes", DiagnosticsReport.bytes(0))
        assertEquals("1,023 bytes", DiagnosticsReport.bytes(1023))
        assertEquals("1,024 bytes (1.0 KB)", DiagnosticsReport.bytes(1024))
        assertEquals("1,610,612,736 bytes (1.5 GB)", DiagnosticsReport.bytes(1_610_612_736))
    }
}
