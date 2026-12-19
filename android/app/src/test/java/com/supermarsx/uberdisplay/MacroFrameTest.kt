package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.MacroFrame
import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadGeometry
import com.supermarsx.uberdisplay.input.touchpad.PadHandle
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import com.supermarsx.uberdisplay.sync.SyncedSettings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The macro pad's place on the screen: the shared frame geometry under the pad's own keys. */
class MacroFrameTest {
    private val screen = PadGeometry.usable(1000f, 600f)
    private val minW = 120f
    private val minH = 90f

    private fun assertRect(expected: PadLayout.Rect, actual: PadLayout.Rect) {
        assertEquals("left", expected.left, actual.left, 0.01f)
        assertEquals("top", expected.top, actual.top, 0.01f)
        assertEquals("right", expected.right, actual.right, 0.01f)
        assertEquals("bottom", expected.bottom, actual.bottom, 0.01f)
    }

    @Test
    fun eachScreenAndOrientationHasItsOwnKeys() {
        assertEquals("macro_full_port_width", PadFrameKeys.key(MacroFrame.FULL_SCREEN, false, "width"))
        assertEquals("macro_overlay_land_anchor", PadFrameKeys.key(MacroFrame.OVERLAY, true, "anchor"))
        val keys = MacroFrame.allKeys()
        assertEquals(24, keys.size)
        assertEquals(24, keys.toSet().size)
        assertTrue(keys.all { MacroFrame.isKey(it) })
        assertFalse(MacroFrame.isKey("macro_size"))
        assertFalse(MacroFrame.isKey("macro_deck"))
        assertFalse(MacroFrame.isKey("touchpad_full_port_width"))

        // A layout saved for landscape leaves portrait at its default.
        val stored = PadFrameKeys.write(MacroFrame.OVERLAY, true, PadFrameSpec(500, 400, 80, 2, 10, -20))
        val landscape = PadFrameKeys.read(MacroFrame.OVERLAY, true, MacroFrame.OVERLAY_DEFAULT) { stored[it] }
        val portrait = PadFrameKeys.read(MacroFrame.OVERLAY, false, MacroFrame.OVERLAY_DEFAULT) { stored[it] }
        assertEquals(PadFrameSpec(500, 400, 80, 2, 10, -20), landscape)
        assertEquals(MacroFrame.OVERLAY_DEFAULT, portrait)
        assertEquals(MacroFrame.OVERLAY_DEFAULT, MacroFrame.default(MacroFrame.OVERLAY))
        assertTrue(MacroFrame.default(MacroFrame.FULL_SCREEN).isFull)
    }

    @Test
    fun theDefaultsAreTheWholeScreenAndAPanelOnTheRight() {
        assertRect(PadLayout.Rect(0f, 0f, 1000f, 600f), PadGeometry.frame(MacroFrame.FULL_DEFAULT, screen, minW, minH))
        // 36 % wide, 62 % tall, centred on the right edge.
        assertRect(PadLayout.Rect(640f, 114f, 1000f, 486f), PadGeometry.frame(MacroFrame.OVERLAY_DEFAULT, screen, minW, minH))
    }

    @Test
    fun movingStaysInsideTheContainer() {
        val pad = PadLayout.Rect(100f, 100f, 400f, 300f)
        assertRect(PadLayout.Rect(150f, 80f, 450f, 280f), PadGeometry.move(pad, 50f, -20f, screen))
        assertRect(PadLayout.Rect(700f, 400f, 1000f, 600f), PadGeometry.move(pad, 5000f, 5000f, screen))
        assertRect(PadLayout.Rect(0f, 0f, 300f, 200f), PadGeometry.move(pad, -5000f, -5000f, screen))
        // Insets (a cutout, system bars) are part of the container's edge.
        val inset = PadGeometry.usable(1000f, 600f, PadGeometry.Insets(left = 40f, bottom = 30f))
        assertRect(PadLayout.Rect(40f, 370f, 340f, 570f), PadGeometry.move(pad, -5000f, 5000f, inset))
    }

    @Test
    fun resizingKeepsTheOppositeEdgeAndTheMinimumSize() {
        val pad = PadLayout.Rect(100f, 100f, 400f, 300f)
        assertRect(
            PadLayout.Rect(100f, 100f, 460f, 350f),
            PadGeometry.resize(pad, PadHandle.BOTTOM_RIGHT, 60f, 50f, screen, minW, minH)
        )
        // Dragged far past the opposite corner: stops at the minimum size.
        assertRect(
            PadLayout.Rect(280f, 210f, 400f, 300f),
            PadGeometry.resize(pad, PadHandle.TOP_LEFT, 900f, 900f, screen, minW, minH)
        )
        // Dragged past the container: stops at its edge.
        assertRect(
            PadLayout.Rect(100f, 100f, 1000f, 300f),
            PadGeometry.resize(pad, PadHandle.RIGHT, 5000f, 0f, screen, minW, minH)
        )
    }

    @Test
    fun aLayoutSnapsToAnchorsAndComesBackAsTheSameRectangle() {
        // 8 px from the right edge and 5 px above the centre line: snaps to middle-right.
        val near = PadLayout.Rect(692f, 145f, 992f, 445f)
        val spec = PadGeometry.spec(near, screen, 90, 14f)
        assertEquals(5, spec.anchor)
        assertEquals(0, spec.x)
        assertEquals(0, spec.y)
        assertEquals(300, spec.width)
        assertRect(PadLayout.Rect(700f, 150f, 1000f, 450f), PadGeometry.frame(spec, screen, minW, minH))
        // Further away it keeps its offset from the nearest anchor.
        val free = PadLayout.Rect(100f, 60f, 400f, 360f)
        val kept = PadGeometry.spec(free, screen, 100, 14f)
        assertEquals(0, kept.anchor)
        assertRect(free, PadGeometry.frame(kept, screen, minW, minH))
    }

    @Test
    fun edgesSnapAfterAResize() {
        val rect = PadLayout.Rect(8f, 100f, 493f, 590f)
        // Left edge to the container, right edge to the centre line, bottom edge to the container.
        assertRect(PadLayout.Rect(0f, 100f, 500f, 600f), MacroFrame.snapEdges(rect, screen, 14f))
        val far = PadLayout.Rect(40f, 100f, 400f, 250f)
        assertRect(far, MacroFrame.snapEdges(far, screen, 14f))
    }

    @Test
    fun anExactSizeIsAppliedAroundTheCentreAndClamped() {
        val pad = PadLayout.Rect(400f, 200f, 600f, 400f)
        // 50 % x 50 % of 1000 x 600 around (500, 300).
        assertRect(PadLayout.Rect(250f, 150f, 750f, 450f), MacroFrame.withSize(pad, screen, 500, 500, minW, minH))
        // Near a corner the pad is pushed back inside.
        val corner = PadLayout.Rect(900f, 500f, 1000f, 600f)
        assertRect(PadLayout.Rect(500f, 300f, 1000f, 600f), MacroFrame.withSize(corner, screen, 500, 500, minW, minH))
        // Too small a number gives the minimum, too large the whole area.
        val tiny = MacroFrame.withSize(pad, screen, 1, 1, minW, minH)
        assertEquals(minW, tiny.width, 0.01f)
        assertEquals(minH, tiny.height, 0.01f)
        assertRect(PadLayout.Rect(0f, 0f, 1000f, 600f), MacroFrame.withSize(pad, screen, 5000, 5000, minW, minH))
        assertEquals(50 to 50, MacroFrame.percent(PadLayout.Rect(250f, 150f, 750f, 450f), screen))
    }

    @Test
    fun layoutsStayOnTheDeviceAndThePadSettingsAreSynced() {
        for (key in MacroFrame.allKeys()) assertFalse(key, SyncedSettings.isSynced(key))
        for (key in listOf("macro_columns", "macro_style", "macro_lock", "macro_size", "macro_hold_ms")) {
            assertTrue(key, SyncedSettings.isSynced(key))
        }
        assertFalse(SyncedSettings.isSynced("macro_deck"))
        assertTrue(SyncedSettings.affectsProfile("macro_deck"))
    }
}
