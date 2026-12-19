package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.PipedInputStream
import java.io.PipedOutputStream
import java.util.concurrent.atomic.AtomicReference

/** One host session on plain streams: the path TCP and the USB accessory link share. */
class HostSessionTest {
    private val listener = RecordingListener()
    private var previous: HostLink.Listener? = null

    @Before
    fun setUp() {
        // Sessions log from their own threads, where android.util.Log is not mocked.
        Diagnostics.setEnabled(false)
        previous = HostLink.listener
        HostLink.listener = listener
        TransportOutbox.tcpQueue.drain()
    }

    private val running = ArrayList<Running>()

    @After
    fun tearDown() {
        // A test that failed half way must not leave its host connected for the next one.
        for (session in running) {
            runCatching { session.toTablet.close() }
            session.thread.join(5_000)
        }
        HostLink.listener = previous
        Diagnostics.setEnabled(true)
        TransportOutbox.tcpQueue.drain()
    }

    private fun Running(env: FakeEnv) = Running(env, ConnectionSettings(sendPollMs = 1)).also { running.add(it) }

    private class Running(val env: FakeEnv, config: ConnectionSettings = ConnectionSettings(sendPollMs = 1)) {
        val toTablet = PipedOutputStream()
        private val input = PipedInputStream(toTablet, 1 shl 20)
        val output = SharedOutput()
        val outcome = AtomicReference<HostSession.Outcome>()
        val thread = Thread {
            outcome.set(HostSession(config, env = env).run(input, output, "192.168.1.20"))
        }.also { it.start() }

        fun sent(): List<Packet> = Wire.sent(output.bytes())

        fun finish(): HostSession.Outcome {
            toTablet.close()
            thread.join(5_000)
            assertFalse(thread.isAlive)
            return outcome.get()
        }
    }

    @Test
    fun greetsWithCapabilitiesThenDeviceInfoWithoutWaitingForTheHost() {
        val session = Running(FakeEnv())
        assertTrue(Wire.waitFor { session.sent().size >= 2 })
        val sent = session.sent()
        val capabilities = sent[0] as Packet.Capabilities
        assertEquals(3, capabilities.codecMask)
        assertEquals(DeviceProtocol.CLIENT_CAP_FLAGS, capabilities.flags)
        assertTrue(sent[1] is Packet.DeviceInfo)
        assertTrue(TransportStatus.tcpActive)
        assertEquals(HostSession.TRANSPORT_TCP, TransportStatus.linkTransport)
        assertEquals("192.168.1.20", TransportStatus.lastHostAddress)

        assertEquals(HostSession.Outcome.ENDED, session.finish())
        assertEquals(listOf("started", "ended"), session.env.events)
        assertEquals(listOf("connected 192.168.1.20", "disconnected"), listener.events)
        assertFalse(TransportStatus.tcpActive)
        assertEquals("", TransportStatus.linkTransport)
        assertFalse(HostSession.busy)
    }

    @Test
    fun sendsDisplayCapsOnceWhenTheHostAsksForThem() {
        val session = Running(FakeEnv())
        session.toTablet.write(Wire.HELLO.toByteArray())
        session.toTablet.write(Wire.capabilities(DeviceProtocol.CAP_FLAG_DISPLAY_CAPS or 3))
        // The host may send Capabilities again; the report is not repeated.
        session.toTablet.write(Wire.capabilities(DeviceProtocol.CAP_FLAG_DISPLAY_CAPS or 3))
        session.toTablet.flush()
        assertTrue(Wire.waitFor { listener.events.count { it == "packet Capabilities" } == 2 })
        // The report goes out through the sender thread; ending the session first would
        // drop it from the queue, as it would for a real host that hung up.
        assertTrue(Wire.waitFor { session.sent().any { it is Packet.DisplayCaps } })
        session.finish()
        val sent = session.sent()
        assertEquals(1, sent.count { it is Packet.DisplayCaps })
        // Right after DeviceInfo.
        assertTrue(sent[1] is Packet.DeviceInfo)
        assertEquals(FakeEnv.SAMPLE_CAPS, sent[2])
    }

    @Test
    fun keepsDisplayCapsFromAHostThatDidNotAsk() {
        val session = Running(FakeEnv())
        session.toTablet.write(Wire.HELLO.toByteArray())
        session.toTablet.write(Wire.capabilities(3))
        session.toTablet.flush()
        assertTrue(Wire.waitFor { listener.events.contains("packet Capabilities") })
        session.finish()
        assertEquals(0, session.sent().count { it is Packet.DisplayCaps })
    }

    @Test
    fun decodesVideoAndAcknowledgesEveryFrame() {
        val session = Running(FakeEnv())
        val picture = ByteArray(150_000) { (it * 7).toByte() }
        session.toTablet.write(Wire.HELLO.toByteArray())
        session.toTablet.write(Wire.configure(encoderId = 9))
        session.toTablet.write(Wire.frame(picture))
        session.toTablet.write(Wire.frame(byteArrayOf(1, 2, 3)))
        session.toTablet.flush()
        assertTrue(Wire.waitFor { session.sent().count { it is Packet.FrameDone } == 2 })
        session.finish()
        assertEquals(2, session.env.frames.size)
        assertTrue(picture.contentEquals(session.env.frames[0].data))
        assertTrue(session.env.frames[0].keyframe)
        assertTrue(session.env.events.contains("configure 1280x800"))
        assertEquals(Packet.FrameDone(9), session.sent().first { it is Packet.FrameDone })
    }

    @Test
    fun inputQueuedDuringTheSessionReachesTheHost() {
        val session = Running(FakeEnv())
        assertTrue(Wire.waitFor { TransportStatus.tcpActive })
        // Any client packet takes this road; the test reader happens to know this one.
        HostLink.send(Packet.FrameDone(42))
        assertTrue(Wire.waitFor { session.sent().contains(Packet.FrameDone(42)) })
        session.finish()
    }

    @Test
    fun inputQueuedBeforeTheHostArrivedIsNotReplayed() {
        HostLink.send(Packet.FrameDone(42))
        val session = Running(FakeEnv())
        assertTrue(Wire.waitFor { session.sent().size >= 2 })
        session.finish()
        assertEquals(0, session.sent().count { it is Packet.FrameDone })
    }

    @Test
    fun aSecondHostIsTurnedAwayWhileOneIsConnected() {
        val first = Running(FakeEnv())
        assertTrue(Wire.waitFor { TransportStatus.tcpActive })
        val env = FakeEnv()
        val output = SharedOutput()
        val outcome = HostSession(ConnectionSettings(), env = env)
            .run(ByteArrayInputStream(Wire.HELLO.toByteArray()), output, "usb-accessory")
        assertEquals(HostSession.Outcome.BUSY, outcome)
        // Untouched: nothing written to it, no decoder reset, the first host still linked.
        assertEquals(0, output.bytes().size)
        assertTrue(env.events.isEmpty())
        assertTrue(TransportStatus.tcpActive)
        assertEquals("192.168.1.20", TransportStatus.lastHostAddress)
        first.finish()
        // And the next one is welcome again.
        assertEquals(
            HostSession.Outcome.ENDED,
            HostSession(ConnectionSettings(), env = FakeEnv())
                .run(ByteArrayInputStream(ByteArray(0)), SharedOutput(), "10.0.0.2")
        )
    }

    @Test
    fun aHostThatIsNotAdmittedGetsNothing() {
        val env = FakeEnv()
        val output = SharedOutput()
        val rejectedBefore = TransportStatus.tcpRejected
        val outcome = HostSession(ConnectionSettings(), admit = { false }, env = env)
            .run(ByteArrayInputStream(Wire.HELLO.toByteArray()), output, "10.0.0.9")
        assertEquals(HostSession.Outcome.REJECTED, outcome)
        assertEquals(0, output.bytes().size)
        assertTrue(env.events.isEmpty())
        assertTrue(listener.events.isEmpty())
        assertEquals(rejectedBefore + 1, TransportStatus.tcpRejected)
        assertFalse(HostSession.busy)
    }

    @Test
    fun aListenerThatWasStoppedWhileAskingDropsTheHost() {
        val outcome = HostSession(ConnectionSettings(), stillWanted = { false }, env = FakeEnv())
            .run(ByteArrayInputStream(ByteArray(0)), SharedOutput(), "10.0.0.9")
        assertEquals(HostSession.Outcome.REJECTED, outcome)
    }
}
