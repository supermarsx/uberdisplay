package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.OrientationMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class OrientationModeTest {
    @Test
    fun unknownValuesFollowTheDevice() {
        assertEquals("auto", OrientationMode.normalize(null))
        assertEquals("auto", OrientationMode.normalize("sideways"))
        assertEquals("portrait_reverse", OrientationMode.normalize("portrait_reverse"))
        assertFalse(OrientationMode.isLocked(null))
        assertFalse(OrientationMode.isLocked("auto"))
        assertTrue(OrientationMode.isLocked("landscape"))
    }

    @Test
    fun aLockDisagreesOnlyWhenTheDeviceIsHeldTheOtherWay() {
        assertNull(OrientationMode.locksLandscape("auto"))
        assertFalse(OrientationMode.mismatch("auto", landscapeNow = true))
        assertFalse(OrientationMode.mismatch("auto", landscapeNow = false))
        // The case that looked like a bug: locked to portrait, held in landscape.
        assertTrue(OrientationMode.mismatch("portrait", landscapeNow = true))
        assertTrue(OrientationMode.mismatch("portrait_reverse", landscapeNow = true))
        assertFalse(OrientationMode.mismatch("portrait", landscapeNow = false))
        assertTrue(OrientationMode.mismatch("landscape", landscapeNow = false))
        assertFalse(OrientationMode.mismatch("landscape_reverse", landscapeNow = true))
    }

    @Test
    fun everyModeHasItsOwnLabels() {
        val status = OrientationMode.VALUES.map { OrientationMode.statusText(it) }
        val button = OrientationMode.VALUES.map { OrientationMode.buttonText(it) }
        assertEquals(5, status.toSet().size)
        assertEquals(5, button.toSet().size)
        assertEquals(R.string.orientation_follows, OrientationMode.statusText("auto"))
        assertEquals(R.string.orientation_follows, OrientationMode.statusText("nonsense"))
        assertEquals(R.string.orientation_locked_portrait, OrientationMode.statusText("portrait"))
        assertEquals(R.string.rotate_auto, OrientationMode.buttonText(null))
        assertEquals(R.string.orientation_mismatch_portrait, OrientationMode.mismatchText("portrait_reverse"))
        assertEquals(R.string.orientation_mismatch_landscape, OrientationMode.mismatchText("landscape"))
    }

    @Test
    fun chooserOrderMatchesTheSettingsList() {
        assertEquals(
            listOf("auto", "landscape", "portrait", "landscape_reverse", "portrait_reverse"),
            OrientationMode.VALUES
        )
    }
}
