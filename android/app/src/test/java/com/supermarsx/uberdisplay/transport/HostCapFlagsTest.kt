package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.PipedInputStream
import java.io.PipedOutputStream

/** The host's `Capabilities` flags are readable for the session in progress and only then. */
class HostCapFlagsTest {
    private var previous: HostLink.Listener? = null
    private val toTablet = PipedOutputStream()
    private val input = PipedInputStream(toTablet, 1 shl 16)
    private val thread = Thread {
        HostSession(ConnectionSettings(sendPollMs = 1), env = FakeEnv()).run(input, SharedOutput(), "192.168.1.20")
    }

    @Before
    fun setUp() {
        Diagnostics.setEnabled(false)
        previous = HostLink.listener
        HostLink.listener = RecordingListener()
        TransportOutbox.tcpQueue.drain()
    }

    @After
    fun tearDown() {
        runCatching { toTablet.close() }
        thread.join(5_000)
        HostLink.listener = previous
        Diagnostics.setEnabled(true)
        TransportOutbox.tcpQueue.drain()
    }

    @Test
    fun flagsAreUnknownUntilSentStickyWhileConnectedAndForgottenAfterwards() {
        assertNull(HostSession.hostCapFlags)
        thread.start()
        toTablet.write(Wire.HELLO.toByteArray())
        toTablet.flush()
        assertTrue(Wire.waitFor { TransportStatus.tcpActive })
        // Connected, but the host has not said anything yet.
        assertNull(HostSession.hostCapFlags)

        toTablet.write(Wire.capabilities(DeviceProtocol.CAP_FLAG_MOUSE or 3))
        toTablet.flush()
        assertTrue(Wire.waitFor { HostSession.hostCapFlags == (DeviceProtocol.CAP_FLAG_MOUSE or 3) })

        // A later Capabilities without the bit does not take the feature away.
        toTablet.write(Wire.capabilities(DeviceProtocol.CAP_FLAG_DISPLAY_CAPS))
        toTablet.flush()
        assertTrue(Wire.waitFor { HostSession.hostCapFlags == 0xF })
        assertEquals(DeviceProtocol.CAP_FLAG_MOUSE, HostSession.hostCapFlags!! and DeviceProtocol.CAP_FLAG_MOUSE)

        toTablet.close()
        thread.join(5_000)
        assertNull(HostSession.hostCapFlags)
    }
}
