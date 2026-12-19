package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.Packet
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.SocketTimeoutException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * The direct USB link without Android: a fake accessory that behaves like the real one
 * (whole transfers; a read with a small buffer loses the rest), the reader and writer
 * threads, and real sessions on top.
 */
class AccessoryLinkIoTest {
    /** Each queued array is one USB transfer. A read shorter than it drops the remainder. */
    private class FakeAccessory : InputStream() {
        private val transfers = LinkedBlockingQueue<ByteArray>()
        private val end = ByteArray(0)

        @Volatile
        var lostBytes = 0
            private set

        fun transfer(bytes: ByteArray) {
            var offset = 0
            while (offset < bytes.size) {
                val count = minOf(16 * 1024, bytes.size - offset)
                transfers.add(bytes.copyOfRange(offset, offset + count))
                offset += count
            }
        }

        fun unplug() = transfers.add(end)

        override fun read(): Int = throw UnsupportedOperationException("one byte loses the transfer")

        override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
            val next = transfers.take()
            if (next === end) return -1
            val count = minOf(length, next.size)
            lostBytes += next.size - count
            System.arraycopy(next, 0, buffer, offset, count)
            return count
        }
    }

    private val listener = RecordingListener()
    private var previous: HostLink.Listener? = null

    @Before
    fun setUp() {
        Diagnostics.setEnabled(false)
        previous = HostLink.listener
        HostLink.listener = listener
        TransportOutbox.tcpQueue.drain()
    }

    @After
    fun tearDown() {
        HostLink.listener = previous
        Diagnostics.setEnabled(true)
        TransportOutbox.tcpQueue.drain()
    }

    private class Link(heartbeatMs: Long = 60_000) {
        val accessory = FakeAccessory()
        val handoff = HandoffInputStream()
        val output = SharedOutput()
        val writer = AccessoryWriter(output, heartbeatMs = heartbeatMs).also { it.start() }
        val envs = CopyOnWriteArrayList<FakeEnv>()
        val loop = AccessorySessionLoop(
            handoff, writer, { ConnectionSettings(sendPollMs = 1) },
            newSession = { config, control ->
                val env = FakeEnv().also { envs.add(it) }
                HostSession(config, control = control, transport = HostSession.TRANSPORT_ACCESSORY, env = env)
            }
        )
        val pump = Thread(AccessoryPump(accessory, handoff)).also {
            it.isDaemon = true
            it.start()
        }
        val session = Thread(loop).also {
            it.isDaemon = true
            it.start()
        }

        fun start(nonce: ByteArray) = "UDAC".toByteArray() + byteArrayOf(1) + nonce

        /** The packets the tablet wrote after the first [skip] bytes. */
        fun written(skip: Int, controls: MutableList<Int>? = null): List<Packet> {
            val bytes = output.bytes()
            return if (bytes.size <= skip) emptyList() else Wire.sent(bytes.copyOfRange(skip, bytes.size), controls)
        }

        fun close() {
            handoff.close()
            writer.close()
            accessory.unplug()
            session.join(5_000)
        }
    }

    @Test
    fun aWholeSessionOverTheFakeAccessoryLosesNothing() {
        val link = Link()
        val nonce = ByteArray(16) { (it + 1).toByte() }
        val picture = ByteArray(200_000) { (it * 13).toByte() }
        // Left over from a host that died mid-chunk, in the same transfer as the new start.
        link.accessory.transfer(ByteArray(700) { 0x33 } + link.start(nonce))
        assertTrue(Wire.waitFor { link.output.bytes().size >= 20 })
        assertArrayEquals("UDAK".toByteArray() + nonce, link.output.bytes().copyOf(20))

        // Small chunks, so every 16 KiB transfer ends in the middle of one.
        link.accessory.transfer(
            Wire.HELLO.toByteArray() + Wire.configure(encoderId = 5) + Wire.frame(picture, chunk = 1000)
        )
        assertTrue(Wire.waitFor { link.written(20).any { it is Packet.FrameDone } })
        assertEquals(0, link.accessory.lostBytes)
        assertEquals(1, link.envs.size)
        assertArrayEquals(picture, link.envs[0].frames.single().data)
        assertEquals(HostSession.TRANSPORT_ACCESSORY, TransportStatus.linkTransport)
        assertEquals(listOf("connected usb-accessory"), listener.events)
        val sent = link.written(20)
        assertTrue(sent[0] is Packet.Capabilities)
        assertTrue(sent[1] is Packet.DeviceInfo)

        // Goodbye from the host ends the session but not the link.
        link.accessory.transfer(AccessoryCodec.controlChunk(AccessoryCodec.CONTROL_BYE))
        assertTrue(Wire.waitFor { !TransportStatus.tcpActive && listener.events.contains("disconnected") })
        assertTrue(Wire.waitFor { !HostSession.busy })
        assertEquals(listOf("started", "configure 1280x800", "ended"), link.envs[0].events)
        val controls = ArrayList<Int>()
        link.written(20, controls)
        assertFalse("no goodbye is echoed to a host that left", controls.contains(AccessoryCodec.CONTROL_BYE))

        // The same link serves the next session.
        val before = link.output.bytes().size
        val second = ByteArray(16) { 0x5A }
        link.accessory.transfer(link.start(second) + Wire.HELLO.toByteArray())
        assertTrue(Wire.waitFor { link.envs.size == 2 && link.written(before + 20).size >= 2 })
        assertArrayEquals("UDAK".toByteArray() + second, link.output.bytes().copyOfRange(before, before + 20))
        assertEquals(2, link.loop.sessions)

        link.close()
        assertTrue(Wire.waitFor { !TransportStatus.tcpActive })
        assertFalse(link.session.isAlive)
        assertFalse(HostSession.busy)
    }

    @Test
    fun aNewStartInTheMiddleOfASessionIsPickedUp() {
        val link = Link()
        link.accessory.transfer(link.start(ByteArray(16) { 1 }) + Wire.HELLO.toByteArray())
        assertTrue(Wire.waitFor { TransportStatus.tcpActive })
        // The host process was restarted: a start arrives where a chunk header belongs.
        val nonce = ByteArray(16) { 2 }
        val before = link.output.bytes().size
        link.accessory.transfer(link.start(nonce))
        assertTrue(Wire.waitFor { link.envs.size == 1 && link.envs[0].events.contains("ended") })
        assertTrue(Wire.waitFor { !HostSession.busy })
        // The lost framing ended the session; the host tries again and is answered.
        link.accessory.transfer(link.start(nonce) + Wire.HELLO.toByteArray())
        assertTrue(Wire.waitFor { link.envs.size == 2 })
        val tail = link.output.bytes().let { it.copyOfRange(before, it.size) }
        assertTrue(String(tail, Charsets.ISO_8859_1).contains("UDAK" + String(nonce, Charsets.ISO_8859_1)))
        link.close()
    }

    @Test
    fun whileAnotherTransportHasTheHostTheAccessoryHostIsToldToLeave() {
        val tcp = java.io.PipedOutputStream()
        val tcpInput = java.io.PipedInputStream(tcp)
        val first = Thread {
            HostSession(ConnectionSettings(sendPollMs = 1), env = FakeEnv()).run(tcpInput, SharedOutput(), "10.0.0.2")
        }.also { it.start() }
        assertTrue(Wire.waitFor { TransportStatus.tcpActive })

        val link = Link()
        link.accessory.transfer(link.start(ByteArray(16) { 3 }) + Wire.HELLO.toByteArray())
        val controls = ArrayList<Int>()
        assertTrue(
            Wire.waitFor {
                controls.clear()
                link.written(20, controls)
                controls.contains(AccessoryCodec.CONTROL_BYE)
            }
        )
        assertEquals("10.0.0.2", TransportStatus.lastHostAddress)
        assertEquals(HostSession.TRANSPORT_TCP, TransportStatus.linkTransport)
        assertTrue(link.envs.single().events.isEmpty())
        link.close()
        tcp.close()
        first.join(5_000)
    }

    @Test
    fun unpluggingEndsTheSessionThread() {
        val link = Link()
        link.accessory.transfer(link.start(ByteArray(16)) + Wire.HELLO.toByteArray())
        assertTrue(Wire.waitFor { TransportStatus.tcpActive })
        link.accessory.unplug()
        link.session.join(5_000)
        assertFalse(link.session.isAlive)
        assertFalse(TransportStatus.tcpActive)
        link.writer.close()
    }

    @Test
    fun closingTheHandoffEndsASessionWhoseReaderIsStuck() {
        // Nothing ever comes from the accessory again and its read never returns.
        val link = Link()
        link.accessory.transfer(link.start(ByteArray(16)) + Wire.HELLO.toByteArray())
        assertTrue(Wire.waitFor { TransportStatus.tcpActive })
        link.handoff.close()
        link.session.join(5_000)
        assertFalse(link.session.isAlive)
        assertFalse(TransportStatus.tcpActive)
        assertTrue(link.pump.isAlive)
        link.writer.close()
        link.accessory.unplug()
    }

    @Test
    fun handoffReadTimesOutAndStillWorksAfterwards() {
        val handoff = HandoffInputStream()
        handoff.readTimeoutMs = 50
        try {
            handoff.read()
            fail("nothing was written")
        } catch (_: SocketTimeoutException) {
        }
        assertTrue(handoff.put(byteArrayOf(1, 2, 3, 4), 3))
        val buffer = ByteArray(2)
        assertEquals(2, handoff.read(buffer, 0, 2))
        assertEquals(3, handoff.read())
        handoff.finish()
        assertEquals(-1, handoff.read())
        handoff.close()
        assertFalse(handoff.put(byteArrayOf(1), 1))
    }

    @Test
    fun aFullHandoffHoldsTheReaderBackInsteadOfDroppingBytes() {
        val handoff = HandoffInputStream(capacity = 2)
        val done = CountDownLatch(1)
        Thread {
            for (i in 0 until 50) handoff.put(ByteArray(100) { i.toByte() }, 100)
            handoff.finish()
            done.countDown()
        }.start()
        Thread.sleep(100)
        assertEquals(1L, done.count)
        val all = ByteArrayOutputStream()
        val buffer = ByteArray(33)
        while (true) {
            val count = handoff.read(buffer, 0, buffer.size)
            if (count < 0) break
            all.write(buffer, 0, count)
        }
        assertTrue(done.await(5, TimeUnit.SECONDS))
        assertArrayEquals(ByteArray(5000) { (it / 100).toByte() }, all.toByteArray())
    }

    /** Records each write as one transfer. */
    private class TransferSink : OutputStream() {
        val transfers = CopyOnWriteArrayList<ByteArray>()

        override fun write(value: Int) {
            transfers.add(byteArrayOf(value.toByte()))
        }

        override fun write(bytes: ByteArray, offset: Int, length: Int) {
            transfers.add(bytes.copyOfRange(offset, offset + length))
        }

        fun all(): ByteArray = transfers.fold(ByteArray(0)) { sum, next -> sum + next }
    }

    @Test
    fun writerNeverEndsATransferOnAPacketBoundary() {
        val sink = TransferSink()
        val writer = AccessoryWriter(sink, heartbeatMs = 60_000).also { it.start() }
        val sizes = listOf(512, 1024, 16 * 1024, 40_000, 511, 1)
        var expected = ByteArray(0)
        for ((index, size) in sizes.withIndex()) {
            val bytes = ByteArray(size) { (index + it).toByte() }
            expected += bytes
            writer.send(bytes)
            // One send at a time, so each is its own batch.
            val want = expected.size
            assertTrue(Wire.waitFor { sink.all().size == want })
        }
        assertArrayEquals(expected, sink.all())
        for (transfer in sink.transfers) {
            assertTrue(transfer.size <= 16 * 1024)
            assertTrue("size ${transfer.size}", transfer.size == 1 || transfer.size % 512 != 0)
        }
        writer.close()
    }

    @Test
    fun writerSendsAHeartbeatOnlyWhileIdleAndAsked() {
        val sink = TransferSink()
        val writer = AccessoryWriter(sink, heartbeatMs = 30).also { it.start() }
        Thread.sleep(150)
        assertEquals(0, sink.transfers.size)
        writer.heartbeat = true
        assertTrue(Wire.waitFor { sink.transfers.size >= 2 })
        assertArrayEquals(byteArrayOf(0xFF.toByte(), 1, 0, 1), sink.transfers[0])
        writer.heartbeat = false
        Thread.sleep(100)
        val count = sink.transfers.size
        Thread.sleep(150)
        assertEquals(count, sink.transfers.size)
        writer.close()
    }

    @Test
    fun aWriteThatNeverReturnsIsReportedInsteadOfBlockingTheCaller() {
        val release = CountDownLatch(1)
        val stuck = object : OutputStream() {
            override fun write(value: Int) = Unit

            override fun write(bytes: ByteArray, offset: Int, length: Int) {
                release.await()
            }
        }
        val failures = CopyOnWriteArrayList<IOException>()
        val writer = AccessoryWriter(stuck, writeTimeoutMs = 100, heartbeatMs = 60_000, capacity = 2) {
            failures.add(it)
        }
        writer.start()
        writer.send(byteArrayOf(1))
        Thread.sleep(250)
        val started = System.currentTimeMillis()
        try {
            writer.send(byteArrayOf(2))
            fail("the write in flight is stuck")
        } catch (_: IOException) {
        }
        assertTrue(System.currentTimeMillis() - started < 2_000)
        assertEquals(1, failures.size)
        try {
            writer.send(byteArrayOf(3))
            fail("a failed link stays failed")
        } catch (_: IOException) {
        }
        assertEquals(1, failures.size)
        writer.close()
        release.countDown()
    }

    @Test
    fun closingWithADrainLetsTheGoodbyeOut() {
        val sink = TransferSink()
        val writer = AccessoryWriter(sink, heartbeatMs = 60_000).also { it.start() }
        writer.send(AccessoryCodec.controlChunk(AccessoryCodec.CONTROL_BYE))
        writer.close(drainMs = 2_000)
        assertArrayEquals(byteArrayOf(0xFF.toByte(), 1, 0, 2), sink.all())
        try {
            writer.send(byteArrayOf(1))
            fail("closed")
        } catch (_: IOException) {
        }
    }
}
