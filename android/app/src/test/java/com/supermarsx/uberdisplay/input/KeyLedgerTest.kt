package com.supermarsx.uberdisplay.input

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The device-wide list of keys held on the PC. */
class KeyLedgerTest {
    @Test
    fun aRepeatedPressIsReleasedOnce() {
        val ledger = KeyLedger()
        ledger.down(29)
        ledger.down(29)
        assertTrue(ledger.up(29))
        assertFalse("a second release is not sent", ledger.up(29))
        assertFalse(ledger.isHeld(29))
    }

    @Test
    fun aReleaseOfAKeyNotHeldIsNotSent() {
        val ledger = KeyLedger()
        assertFalse(ledger.up(113))
        // Out of order: the up came first, then the down; the down is held until its own up.
        ledger.down(113)
        assertTrue(ledger.isHeld(113))
        assertTrue(ledger.up(113))
    }

    @Test
    fun releasingEverythingLetsGoOfModifiersLast() {
        val ledger = KeyLedger()
        ledger.down(113)
        ledger.down(29)
        ledger.down(59)
        ledger.down(30)
        assertEquals(listOf(29, 30, 113, 59), ledger.takeAll())
        assertTrue(ledger.held().isEmpty())
        // After a lost link nothing is left to release.
        assertFalse(ledger.up(29))
    }
}
