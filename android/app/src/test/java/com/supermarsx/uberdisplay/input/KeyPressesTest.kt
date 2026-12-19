package com.supermarsx.uberdisplay.input

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The on-screen keyboard's fingers and keys: every key-down gets exactly one key-up. */
class KeyPressesTest {
    private val sent = ArrayList<String>()
    private val repeats = ArrayList<Int>()
    private val presses = KeyPresses<String>(object : KeyPresses.Out {
        override fun key(code: Int, down: Boolean) {
            sent.add((if (down) "+" else "-") + code)
        }

        override fun repeat(code: Int) {
            repeats.add(code)
        }
    })

    private val shift = 59
    private val ctrl = 113
    private val a = 29
    private val b = 30

    /** Every key sent down was sent up as often, and nothing is left held. */
    private fun assertBalanced() {
        val downs = sent.filter { it.startsWith("+") }.map { it.drop(1) }.toSet()
        for (code in downs) assertTrue("$code went up in $sent", "-$code" in sent)
        assertTrue(presses.downOnPc().isEmpty())
    }

    @Test
    fun aKeyGoesUpWhenItsFingerLifts() {
        presses.pressKey(0, "a", a, repeat = true)
        assertEquals(listOf(a), repeats)
        presses.lift(0)
        assertEquals(listOf("+29", "-29"), sent)
        assertEquals(listOf(a, 0), repeats)
        assertBalanced()
    }

    @Test
    fun slidingOffKeepsTheKeyTheFingerLandedOn() {
        presses.pressKey(0, "a", a, repeat = false)
        // A move onto b changes nothing: the view does not tell the tracker of moves.
        presses.lift(0)
        assertEquals(listOf("+29", "-29"), sent)
    }

    @Test
    fun aSecondFingerHasItsOwnKeyAndLiftsOnlyThat() {
        presses.pressKey(0, "a", a, repeat = true)
        presses.pressKey(1, "b", b, repeat = true)
        // The repeat moves to the newest key.
        assertEquals(listOf(a, 0, b), repeats)
        presses.lift(0)
        assertEquals(listOf("+29", "+30", "-29"), sent)
        // Lifting a, not b, leaves b repeating.
        assertEquals(listOf(a, 0, b), repeats)
        presses.lift(1)
        assertEquals(listOf("+29", "+30", "-29", "-30"), sent)
        assertBalanced()
    }

    @Test
    fun twoFingersOnOneKeyReleaseItWithTheLast() {
        presses.pressKey(0, "a", a, repeat = false)
        presses.pressKey(1, "a", a, repeat = false)
        presses.lift(0)
        assertEquals(listOf("+29", "+29"), sent)
        presses.lift(1)
        assertEquals(listOf("+29", "+29", "-29"), sent)
    }

    @Test
    fun aCancelledTouchReleasesEverythingAndLatchesNothing() {
        presses.pressModifier(0, "shift", shift)
        presses.pressKey(1, "a", a, repeat = true)
        presses.cancel()
        assertEquals(listOf("+59", "+29", "-59", "-29"), sent)
        assertEquals(0, repeats.last())
        assertTrue(presses.latchedCodes().isEmpty())
        assertBalanced()
    }

    @Test
    fun aStaleFingerIsReleasedBeforeItLandsAgain() {
        presses.pressKey(0, "a", a, repeat = false)
        // The view missed the lift of finger 0; the same id lands on b.
        presses.pressKey(0, "b", b, repeat = false)
        assertEquals(listOf("+29", "-29", "+30"), sent)
        presses.lift(0)
        assertBalanced()
    }

    @Test
    fun aNewGestureReleasesWhatAnEarlierOneLeftHeld() {
        presses.pressKey(3, "a", a, repeat = false)
        presses.gestureStarted()
        assertEquals(listOf("+29", "-29"), sent)
        assertBalanced()
    }

    @Test
    fun aTappedModifierLatchesForOneKeyPress() {
        presses.pressModifier(0, "shift", shift)
        presses.lift(0)
        assertEquals(listOf("+59"), sent)
        assertEquals(setOf(shift), presses.latchedCodes())
        presses.pressKey(0, "a", a, repeat = false)
        presses.lift(0)
        assertEquals(listOf("+59", "+29", "-29", "-59"), sent)
        assertBalanced()
    }

    @Test
    fun aSecondTapLetsGoOfALatchedModifier() {
        presses.pressModifier(0, "ctrl", ctrl)
        presses.lift(0)
        presses.pressModifier(0, "ctrl", ctrl)
        presses.lift(0)
        assertEquals(listOf("+113", "-113"), sent)
        assertBalanced()
    }

    @Test
    fun aModifierHeldThroughAChordDoesNotLatch() {
        presses.pressModifier(0, "ctrl", ctrl)
        presses.pressKey(1, "a", a, repeat = false)
        presses.lift(1)
        presses.lift(0)
        assertEquals(listOf("+113", "+29", "-29", "-113"), sent)
        assertBalanced()
    }

    @Test
    fun withoutStickyModifiersALiftedModifierGoesUp() {
        presses.sticky = false
        presses.pressModifier(0, "shift", shift)
        presses.lift(0)
        assertEquals(listOf("+59", "-59"), sent)
    }

    @Test
    fun pausingOrHidingReleasesHeldKeysAndLatchedModifiers() {
        presses.pressModifier(0, "shift", shift)
        presses.lift(0)
        presses.pressModifier(1, "ctrl", ctrl)
        presses.pressKey(2, "a", a, repeat = true)
        presses.releaseAll()
        // Held keys first, then the latched modifier; the repeat stops.
        assertEquals(listOf("+59", "+113", "+29", "-113", "-29", "-59"), sent)
        assertEquals(0, repeats.last())
        assertBalanced()
        // A lift after the release sends nothing more.
        presses.lift(2)
        assertEquals(6, sent.size)
    }

    @Test
    fun aTypedCharacterHoldsNothingButEndsItsRepeatOnLift() {
        presses.pressTyped(0, "é")
        presses.lift(0)
        assertTrue(sent.isEmpty())
        assertEquals(listOf(0), repeats)
    }

    @Test
    fun aCancelKeepsModifiersLatchedBeforeTheTouch() {
        presses.pressModifier(0, "shift", shift)
        presses.lift(0)
        presses.pressKey(0, "a", a, repeat = false)
        presses.cancel()
        assertEquals(setOf(shift), presses.latchedCodes())
        presses.releaseAll()
        assertBalanced()
    }
}
