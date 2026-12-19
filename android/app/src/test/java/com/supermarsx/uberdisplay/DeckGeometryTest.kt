package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.deck.DeckExtra
import com.supermarsx.uberdisplay.input.deck.DeckGeometry
import com.supermarsx.uberdisplay.input.deck.DeckLimits
import com.supermarsx.uberdisplay.input.deck.DeckPreset
import com.supermarsx.uberdisplay.input.deck.DeckRegions
import com.supermarsx.uberdisplay.input.deck.DeckSide
import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeckGeometryTest {
    private val portrait = PadLayout.Rect(0f, 0f, 800f, 1200f)
    private val landscape = PadLayout.Rect(0f, 0f, 1200f, 800f)
    private val limits = DeckLimits(
        minKeyboardWidth = 300f, minKeyboardHeight = 200f, minPadWidth = 120f, minPadHeight = 100f, gap = 8f
    )

    private fun inside(r: PadLayout.Rect, c: PadLayout.Rect) =
        r.left >= c.left - 0.01f && r.top >= c.top - 0.01f && r.right <= c.right + 0.01f && r.bottom <= c.bottom + 0.01f

    private fun assertRect(expected: PadLayout.Rect, actual: PadLayout.Rect?) {
        assertNotNull(actual)
        assertEquals("left", expected.left, actual!!.left, 0.01f)
        assertEquals("top", expected.top, actual.top, 0.01f)
        assertEquals("right", expected.right, actual.right, 0.01f)
        assertEquals("bottom", expected.bottom, actual.bottom, 0.01f)
    }

    private fun assertSound(name: String, regions: DeckRegions, container: PadLayout.Rect) {
        assertTrue("$name keyboard inside", inside(regions.keyboard, container))
        assertTrue("$name pad inside", inside(regions.pad, container))
        assertTrue("$name keyboard has a size", regions.keyboard.width > 0f && regions.keyboard.height > 0f)
        assertTrue("$name pad has a size", regions.pad.width > 0f && regions.pad.height > 0f)
        regions.extra?.let {
            assertTrue("$name extra inside", inside(it, container))
            assertFalse("$name extra clear of keyboard", DeckGeometry.overlaps(it, regions.keyboard))
            assertFalse("$name extra clear of pad", DeckGeometry.overlaps(it, regions.pad))
        }
    }

    @Test
    fun everyPresetStaysInsideTheContainerInBothOrientations() {
        for (container in listOf(portrait, landscape)) {
            val land = container.width > container.height
            for (preset in DeckPreset.values()) {
                for (extra in DeckExtra.values()) {
                    for (side in DeckSide.values()) {
                        val regions = DeckGeometry.layout(preset, container, land, 350, limits, extra, side)
                        assertSound("$preset $extra $side land=$land", regions, container)
                        if (preset != DeckPreset.SPLIT) {
                            assertFalse("$preset halves apart", DeckGeometry.overlaps(regions.keyboard, regions.pad))
                        }
                    }
                }
            }
        }
    }

    @Test
    fun belowPutsThePadUnderTheKeyboardWithTheGapBetween() {
        val r = DeckGeometry.preset(DeckPreset.BELOW, portrait, 400, limits)
        val padHeight = (1200f - 8f) * 0.4f
        assertRect(PadLayout.Rect(0f, 1200f - padHeight, 800f, 1200f), r.pad)
        assertEquals(1200f - padHeight - 8f, r.keyboard.bottom, 0.01f)
        assertEquals(0f, r.keyboard.top, 0f)
        assertFalse(r.dividerVertical)
        assertEquals(r.keyboard.bottom, r.divider!!.top, 0.01f)
        assertEquals(r.pad.top, r.divider!!.bottom, 0.01f)
        assertEquals(0f, r.splitGap, 0f)
    }

    @Test
    fun rightAndLeftMirrorEachOther() {
        val right = DeckGeometry.preset(DeckPreset.RIGHT, landscape, 300, limits)
        val left = DeckGeometry.preset(DeckPreset.LEFT, landscape, 300, limits)
        val padWidth = (1200f - 8f) * 0.3f
        assertEquals(1200f - padWidth, right.pad.left, 0.01f)
        assertEquals(1200f, right.pad.right, 0f)
        assertEquals(0f, right.keyboard.left, 0f)
        assertEquals(padWidth, left.pad.right, 0.01f)
        assertEquals(1200f, left.keyboard.right, 0f)
        assertEquals(right.keyboard.width, left.keyboard.width, 0.01f)
        assertTrue(right.dividerVertical && left.dividerVertical)
        // Full height on both sides.
        assertEquals(800f, right.pad.height, 0f)
        assertEquals(800f, left.keyboard.height, 0f)
    }

    @Test
    fun centreKeepsASmallPadInTheMiddleOfItsBand() {
        val r = DeckGeometry.preset(DeckPreset.CENTRE, landscape, 300, limits)
        val below = DeckGeometry.preset(DeckPreset.BELOW, landscape, 300, limits)
        assertRect(below.keyboard, r.keyboard)
        assertEquals(below.pad.height, r.pad.height, 0.01f)
        assertEquals(r.pad.height * DeckGeometry.CENTRE_ASPECT, r.pad.width, 0.01f)
        assertEquals(600f, (r.pad.left + r.pad.right) / 2f, 0.01f)
        assertTrue(r.pad.width < below.pad.width)
        // On a narrow screen the pad never gets wider than the screen.
        val narrow = DeckGeometry.preset(DeckPreset.CENTRE, PadLayout.Rect(0f, 0f, 300f, 1200f), 700, limits)
        assertEquals(300f, narrow.pad.width, 0.01f)
    }

    @Test
    fun splitPutsThePadInTheMiddleAndTellsTheKeyboardHowMuchToLeaveFree() {
        val r = DeckGeometry.preset(DeckPreset.SPLIT, landscape, 300, limits)
        assertRect(landscape, r.keyboard)
        val padWidth = (1200f - 16f) * 0.3f
        assertEquals(padWidth, r.pad.width, 0.01f)
        assertEquals(600f, (r.pad.left + r.pad.right) / 2f, 0.01f)
        assertEquals((padWidth + 16f) / 1200f, r.splitGap, 0.0001f)
        assertEquals(800f, r.pad.height, 0f)
    }

    @Test
    fun theShareIsClampedToItsRange() {
        val low = DeckGeometry.padLength(0, 1000f, 0f, 0f, 0f)
        val high = DeckGeometry.padLength(1000, 1000f, 0f, 0f, 0f)
        assertEquals(DeckGeometry.MIN_SHARE.toFloat(), low, 0.01f)
        assertEquals(DeckGeometry.MAX_SHARE.toFloat(), high, 0.01f)
        assertEquals(350f, DeckGeometry.padLength(350, 1000f, 0f, 0f, 0f), 0.01f)
    }

    @Test
    fun minimumSizesWinOverTheShare() {
        // The pad may not fall under its minimum.
        assertEquals(400f, DeckGeometry.padLength(150, 1000f, 400f, 100f, 0f), 0.01f)
        // The keyboard may not either.
        assertEquals(200f, DeckGeometry.padLength(700, 1000f, 100f, 800f, 0f), 0.01f)
        // Both minimums together do not fit: divided in their proportion, nothing negative.
        assertEquals(250f, DeckGeometry.padLength(350, 1000f, 500f, 1500f, 0f), 0.01f)
        assertEquals(0f, DeckGeometry.padLength(350, 0f, 100f, 100f, 8f), 0f)
        val tiny = DeckGeometry.preset(DeckPreset.BELOW, PadLayout.Rect(0f, 0f, 200f, 150f), 350, limits)
        assertSound("tiny", tiny, PadLayout.Rect(0f, 0f, 200f, 150f))
    }

    @Test
    fun draggingTheDividerGivesTheShareUnderTheFinger() {
        for (preset in listOf(DeckPreset.BELOW, DeckPreset.RIGHT, DeckPreset.LEFT, DeckPreset.CENTRE, DeckPreset.SPLIT)) {
            for (share in listOf(200, 350, 500, 650)) {
                val r = DeckGeometry.preset(preset, landscape, share, DeckLimits(gap = 8f))
                val d = r.divider!!
                val got = DeckGeometry.shareAt(preset, landscape, (d.left + d.right) / 2f, (d.top + d.bottom) / 2f, 8f)
                assertEquals("$preset $share", share, got)
            }
        }
        assertEquals(DeckGeometry.MIN_SHARE, DeckGeometry.shareAt(DeckPreset.BELOW, landscape, 0f, 800f, 8f))
        assertEquals(DeckGeometry.MAX_SHARE, DeckGeometry.shareAt(DeckPreset.BELOW, landscape, 0f, 0f, 8f))
        assertEquals(DeckGeometry.DEFAULT_SHARE, DeckGeometry.shareAt(DeckPreset.RIGHT, PadLayout.Rect(0f, 0f, 8f, 8f), 0f, 0f, 8f))
    }

    @Test
    fun theThirdRegionTakesItsEdgeAndTheRestIsShared() {
        val (main, extra) = DeckGeometry.carve(landscape, DeckExtra.NUMPAD, DeckSide.RIGHT, 200, 8f)
        assertRect(PadLayout.Rect(960f, 0f, 1200f, 800f), extra)
        assertRect(PadLayout.Rect(0f, 0f, 952f, 800f), main)
        val (below, strip) = DeckGeometry.carve(portrait, DeckExtra.MACROS, DeckSide.TOP, 100, 8f)
        assertRect(PadLayout.Rect(0f, 0f, 800f, 120f), strip)
        assertEquals(128f, below.top, 0.01f)
        // The size is clamped, and no region means the whole container.
        assertEquals(320f, DeckGeometry.carve(portrait, DeckExtra.MACROS, DeckSide.LEFT, 900, 0f).second!!.width, 0.01f)
        assertEquals(80f, DeckGeometry.carve(portrait, DeckExtra.MACROS, DeckSide.LEFT, 0, 0f).second!!.width, 0.01f)
        assertEquals(portrait to null, DeckGeometry.carve(portrait, DeckExtra.NONE, DeckSide.TOP, 200, 8f))
    }

    @Test
    fun automaticSideFollowsWhatTheRegionHolds() {
        assertEquals(DeckSide.TOP, DeckGeometry.side(DeckExtra.MACROS, DeckSide.AUTO, true))
        assertEquals(DeckSide.TOP, DeckGeometry.side(DeckExtra.MACROS, DeckSide.AUTO, false))
        assertEquals(DeckSide.RIGHT, DeckGeometry.side(DeckExtra.NUMPAD, DeckSide.AUTO, true))
        assertEquals(DeckSide.BOTTOM, DeckGeometry.side(DeckExtra.NUMPAD, DeckSide.AUTO, false))
        assertEquals(DeckSide.LEFT, DeckGeometry.side(DeckExtra.NUMPAD, DeckSide.LEFT, true))
    }

    @Test
    fun layoutSharesWhatTheThirdRegionLeaves() {
        val r = DeckGeometry.layout(DeckPreset.RIGHT, landscape, true, 350, limits, DeckExtra.MACROS, DeckSide.TOP, 200)
        assertRect(PadLayout.Rect(0f, 0f, 1200f, 160f), r.extra)
        assertEquals(168f, r.keyboard.top, 0.01f)
        assertEquals(168f, r.pad.top, 0.01f)
        assertRect(PadLayout.Rect(0f, 168f, 1200f, 800f), r.main)
    }

    @Test
    fun customUsesTheStoredFramesWhenTheyAreApart() {
        val r = DeckGeometry.layout(DeckPreset.CUSTOM, landscape, true, 350, DeckLimits())
        assertRect(PadLayout.Rect(0f, 0f, 1200f, 480f), r.keyboard)
        assertRect(PadLayout.Rect(300f, 496f, 900f, 800f), r.pad)
        assertNull(r.divider)
    }

    @Test
    fun customPushesAnOverlappingPadOffTheKeyboard() {
        val keyboard = PadFrameSpec(width = 1000, height = 600, anchor = 1)
        val pad = PadFrameSpec(width = 400, height = 300, anchor = 4)
        val r = DeckGeometry.layout(
            DeckPreset.CUSTOM, landscape, true, 350, DeckLimits(), customKeyboard = keyboard, customPad = pad
        )
        assertFalse(DeckGeometry.overlaps(r.keyboard, r.pad))
        assertEquals(480f, r.pad.top, 0.01f)
        assertTrue(inside(r.pad, landscape))
        // Allowed to overlap: the frames stay exactly where they were stored.
        val over = DeckGeometry.layout(
            DeckPreset.CUSTOM, landscape, true, 350, DeckLimits(), customKeyboard = keyboard, customPad = pad,
            allowOverlap = true
        )
        assertTrue(DeckGeometry.overlaps(over.keyboard, over.pad))
        assertEquals(280f, over.pad.top, 0.01f)
    }

    @Test
    fun customFallsBackToBelowWhenTheFramesCannotBeSeparated() {
        val full = PadFrameSpec(width = 1000, height = 1000)
        val r = DeckGeometry.layout(
            DeckPreset.CUSTOM, landscape, true, 350, limits, customKeyboard = full, customPad = full
        )
        val below = DeckGeometry.preset(DeckPreset.BELOW, landscape, 350, limits)
        assertRect(below.keyboard, r.keyboard)
        assertRect(below.pad, r.pad)
        assertNull(r.divider)
    }

    @Test
    fun aMovedFrameIsPushedTheShortestWayOrRefused() {
        val fixed = PadLayout.Rect(0f, 0f, 1200f, 400f)
        // Dropped 50 into the keyboard from below: pushed back down.
        val pushed = DeckGeometry.resolve(PadLayout.Rect(100f, 350f, 500f, 650f), fixed, landscape)
        assertRect(PadLayout.Rect(100f, 400f, 500f, 700f), pushed)
        // Nothing to push when the frames only touch.
        val touching = PadLayout.Rect(100f, 400f, 500f, 700f)
        assertRect(touching, DeckGeometry.resolve(touching, fixed, landscape))
        // No room anywhere beside a frame that fills the container: refused.
        assertNull(DeckGeometry.resolve(PadLayout.Rect(100f, 100f, 500f, 400f), landscape, landscape))
        // A frame dragged outside comes back inside first.
        val back = DeckGeometry.resolve(PadLayout.Rect(1100f, 700f, 1500f, 1000f), fixed, landscape)
        assertRect(PadLayout.Rect(800f, 500f, 1200f, 800f), back)
    }

    @Test
    fun snappingMeetsTheContainerAndTheOtherFrame() {
        val other = PadLayout.Rect(0f, 0f, 1200f, 400f)
        // 6 from the left edge and 5 below the keyboard: both snap.
        val snapped = DeckGeometry.snap(PadLayout.Rect(6f, 405f, 406f, 705f), landscape, other, 10f)
        assertRect(PadLayout.Rect(0f, 400f, 400f, 700f), snapped)
        // The centre line of the container.
        val centred = DeckGeometry.snap(PadLayout.Rect(393f, 450f, 793f, 650f), landscape, null, 10f)
        assertEquals(400f, centred.left, 0.01f)
        // Out of reach: left alone.
        val free = PadLayout.Rect(100f, 500f, 400f, 650f)
        assertRect(free, DeckGeometry.snap(free, landscape, other, 10f))
        // The size never changes.
        assertEquals(400f, snapped.width, 0.01f)
        assertEquals(300f, snapped.height, 0.01f)
    }

    @Test
    fun presetNamesRoundTrip() {
        for (preset in DeckPreset.values()) assertEquals(preset, DeckPreset.of(preset.value))
        assertEquals(DeckPreset.BELOW, DeckPreset.of(null))
        assertEquals(DeckPreset.BELOW, DeckPreset.of("nonsense"))
        assertEquals(DeckExtra.NONE, DeckExtra.of("x"))
        assertEquals(DeckSide.AUTO, DeckSide.of(null))
        assertTrue(DeckPreset.SPLIT.sideBySide)
        assertFalse(DeckPreset.CENTRE.sideBySide)
    }
}
