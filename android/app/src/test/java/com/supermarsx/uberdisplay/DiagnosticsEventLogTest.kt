package com.supermarsx.uberdisplay

import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import java.util.concurrent.CountDownLatch

class DiagnosticsEventLogTest {
    @get:Rule
    val androidLog = AndroidLogRule()

    @Before
    fun setUp() {
        Diagnostics.setEnabled(true)
        Diagnostics.clearEvents()
    }

    @After
    fun tearDown() {
        Diagnostics.setEnabled(true)
        Diagnostics.clearEvents()
    }

    @Test
    fun infoAndErrorAreRecordedInOrder() {
        val before = System.currentTimeMillis()
        Diagnostics.logInfo("tcp_handshake version=4")
        Diagnostics.logError("tcp_session_ended")
        val events = Diagnostics.events()
        assertEquals(listOf("tcp_handshake version=4", "tcp_session_ended"), events.map { it.message })
        assertEquals(listOf(Diagnostics.Severity.INFO, Diagnostics.Severity.ERROR), events.map { it.severity })
        assertTrue(events.all { it.atMs >= before && it.atMs <= System.currentTimeMillis() })
    }

    @Test
    fun errorWithThrowableNamesIt() {
        Diagnostics.logError("display_caps_failed", IllegalStateException("no display"))
        assertEquals(
            "display_caps_failed (IllegalStateException: no display)",
            Diagnostics.events().single().message
        )
    }

    @Test
    fun nothingIsRecordedWhileDisabled() {
        Diagnostics.setEnabled(false)
        Diagnostics.logInfo("ignored")
        Diagnostics.logError("ignored", RuntimeException())
        assertTrue(Diagnostics.events().isEmpty())
    }

    @Test
    fun onlyTheNewestEventsAreKept() {
        for (i in 1..Diagnostics.MAX_EVENTS + 25) Diagnostics.record(Diagnostics.Severity.INFO, "event $i", i.toLong())
        val events = Diagnostics.events()
        assertEquals(Diagnostics.MAX_EVENTS, events.size)
        assertEquals("event 26", events.first().message)
        assertEquals("event ${Diagnostics.MAX_EVENTS + 25}", events.last().message)
    }

    @Test
    fun recordingFromManyThreadsLosesNothing() {
        val threads = 8
        val each = 50
        val start = CountDownLatch(1)
        val workers = (1..threads).map { t ->
            Thread {
                start.await()
                // record() uses no Android class, so it is safe off the test thread.
                for (i in 1..each) Diagnostics.record(Diagnostics.Severity.INFO, "t$t-$i")
            }.also { it.start() }
        }
        start.countDown()
        workers.forEach { it.join(5_000) }
        val events = Diagnostics.events()
        assertEquals(threads * each, events.size)
        assertEquals(threads * each, events.map { it.message }.toSet().size)
    }

    @Test
    fun eventsReturnsACopy() {
        Diagnostics.logInfo("one")
        val copy = Diagnostics.events()
        Diagnostics.logInfo("two")
        assertEquals(1, copy.size)
        assertEquals(2, Diagnostics.events().size)
    }
}
