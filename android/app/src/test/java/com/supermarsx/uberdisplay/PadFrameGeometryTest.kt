package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.touchpad.PadAspect
import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadGeometry
import com.supermarsx.uberdisplay.input.touchpad.PadHandle
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import com.supermarsx.uberdisplay.input.touchpad.PadZones
import com.supermarsx.uberdisplay.settings.SettingsProfile
import com.supermarsx.uberdisplay.settings.TouchpadLayoutPrefs
import com.supermarsx.uberdisplay.sync.SyncedSettings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The touchpad's layout: frame, insets, saved keys, shapes, snapping, handles and zones. */
class PadFrameGeometryTest {
    private val screen = PadGeometry.usable(1000f, 600f)

    private fun assertRect(expected: PadLayout.Rect, actual: PadLayout.Rect, delta: Float = 0.01f) {
        assertEquals("left", expected.left, actual.left, delta)
        assertEquals("top", expected.top, actual.top, delta)
        assertEquals("right", expected.right, actual.right, delta)
        assertEquals("bottom", expected.bottom, actual.bottom, delta)
    }

    // region frame from width, height and anchor

    @Test
    fun defaultLayoutFillsTheUsableArea() {
        assertTrue(PadFrameSpec().isFull)
        assertRect(PadLayout.Rect(0f, 0f, 1000f, 600f), PadGeometry.frame(PadFrameSpec(), screen, 100f, 80f))
    }

    @Test
    fun frameFollowsSizeAndAnchor() {
        val half = PadFrameSpec(width = 500, height = 500)
        assertRect(PadLayout.Rect(0f, 0f, 500f, 300f), PadGeometry.frame(half.copy(anchor = 0), screen, 100f, 80f))
        assertRect(PadLayout.Rect(250f, 150f, 750f, 450f), PadGeometry.frame(half.copy(anchor = 4), screen, 100f, 80f))
        assertRect(PadLayout.Rect(250f, 300f, 750f, 600f), PadGeometry.frame(half.copy(anchor = 7), screen, 100f, 80f))
        assertRect(PadLayout.Rect(500f, 300f, 1000f, 600f), PadGeometry.frame(half.copy(anchor = 8), screen, 100f, 80f))
    }

    @Test
    fun offsetMovesThePadAwayFromItsAnchorButNeverOffScreen() {
        val spec = PadFrameSpec(width = 500, height = 500, anchor = 0, x = 100, y = 50)
        assertRect(PadLayout.Rect(100f, 30f, 600f, 330f), PadGeometry.frame(spec, screen, 100f, 80f))
        val far = spec.copy(x = 900, y = 900)
        assertRect(PadLayout.Rect(500f, 300f, 1000f, 600f), PadGeometry.frame(far, screen, 100f, 80f))
        val back = spec.copy(x = -900, y = -900)
        assertRect(PadLayout.Rect(0f, 0f, 500f, 300f), PadGeometry.frame(back, screen, 100f, 80f))
    }

    @Test
    fun frameIsNeverSmallerThanTheMinimumNorLargerThanTheScreen() {
        val tiny = PadGeometry.frame(PadFrameSpec(width = 50, height = 50), screen, 200f, 150f)
        assertEquals(200f, tiny.width, 0.01f)
        assertEquals(150f, tiny.height, 0.01f)
        // A minimum the screen cannot hold gives way to the screen.
        val small = PadGeometry.usable(120f, 100f)
        val fitted = PadGeometry.frame(PadFrameSpec(width = 50, height = 50), small, 200f, 150f)
        assertRect(PadLayout.Rect(0f, 0f, 120f, 100f), fitted)
    }

    @Test
    fun storedValuesOutOfRangeAreBroughtBack() {
        val s = PadFrameSpec(width = 5000, height = -3, opacity = 0, anchor = 12, x = 99999, y = -99999).sanitized()
        assertEquals(PadFrameSpec.FULL, s.width)
        assertEquals(PadFrameSpec.MIN_SIZE, s.height)
        assertEquals(PadFrameSpec.MIN_OPACITY, s.opacity)
        assertEquals(8, s.anchor)
        assertEquals(1000, s.x)
        assertEquals(-1000, s.y)
    }

    // endregion

    // region screen and safe insets

    @Test
    fun insetsShrinkTheUsableArea() {
        val area = PadGeometry.usable(1000f, 600f, PadGeometry.Insets(left = 80f, top = 10f, right = 0f, bottom = 40f))
        assertRect(PadLayout.Rect(80f, 10f, 1000f, 560f), area)
        // A full-size pad stays clear of the cutout.
        assertRect(area, PadGeometry.frame(PadFrameSpec(), area, 100f, 80f))
        // An anchored pad is placed inside the usable area, not the screen.
        val corner = PadGeometry.frame(PadFrameSpec(width = 500, height = 500, anchor = 0), area, 100f, 80f)
        assertEquals(80f, corner.left, 0.01f)
        assertEquals(10f, corner.top, 0.01f)
    }

    @Test
    fun insetsThatLeaveNothingAreIgnored() {
        val area = PadGeometry.usable(300f, 200f, PadGeometry.Insets(left = 200f, right = 200f, top = 150f, bottom = 150f))
        assertRect(PadLayout.Rect(0f, 0f, 300f, 200f), area)
        assertRect(PadLayout.Rect(0f, 0f, 1f, 1f), PadGeometry.usable(0f, 0f))
    }

    @Test
    fun clampKeepsARectInsideTheUsableArea() {
        val area = PadGeometry.usable(1000f, 600f, PadGeometry.Insets(left = 50f))
        assertRect(PadLayout.Rect(50f, 0f, 350f, 200f), PadGeometry.clamp(PadLayout.Rect(-100f, -40f, 200f, 160f), area))
        assertRect(PadLayout.Rect(700f, 400f, 1000f, 600f), PadGeometry.clamp(PadLayout.Rect(900f, 500f, 1200f, 700f), area))
        // Larger than the area: shrunk to it.
        assertRect(PadLayout.Rect(50f, 0f, 1000f, 600f), PadGeometry.clamp(PadLayout.Rect(0f, 0f, 2000f, 900f), area))
    }

    @Test
    fun moveStopsAtTheEdges() {
        val rect = PadLayout.Rect(100f, 100f, 400f, 300f)
        assertRect(PadLayout.Rect(150f, 120f, 450f, 320f), PadGeometry.move(rect, 50f, 20f, screen))
        assertRect(PadLayout.Rect(700f, 400f, 1000f, 600f), PadGeometry.move(rect, 5000f, 5000f, screen))
        assertRect(PadLayout.Rect(0f, 0f, 300f, 200f), PadGeometry.move(rect, -5000f, -5000f, screen))
    }

    // endregion

    // region per-orientation storage keys

    @Test
    fun eachOrientationHasItsOwnKeys() {
        assertEquals("touchpad_full_land_width", PadFrameKeys.key(PadFrameKeys.FULL_SCREEN, true, "width"))
        assertEquals("touchpad_full_port_width", PadFrameKeys.key(PadFrameKeys.FULL_SCREEN, false, "width"))
        assertEquals("touchpad_overlay_land_anchor", PadFrameKeys.key(PadFrameKeys.OVERLAY, true, "anchor"))
        val land = PadFrameKeys.keys(PadFrameKeys.FULL_SCREEN, true)
        val port = PadFrameKeys.keys(PadFrameKeys.FULL_SCREEN, false)
        assertEquals(6, land.size)
        assertTrue(land.intersect(port.toSet()).isEmpty())
        assertTrue(land.intersect(PadFrameKeys.keys(PadFrameKeys.OVERLAY, true).toSet()).isEmpty())
    }

    @Test
    fun layoutsAreWrittenAndReadBackPerOrientation() {
        val store = HashMap<String, Int>()
        val land = PadFrameSpec(width = 600, height = 700, opacity = 80, anchor = 2, x = -30, y = 12)
        store.putAll(PadFrameKeys.write(PadFrameKeys.FULL_SCREEN, true, land))
        assertEquals(land, PadFrameKeys.read(PadFrameKeys.FULL_SCREEN, true, PadFrameSpec()) { store[it] })
        // The other orientation and the other screen are untouched: they read the default.
        assertEquals(PadFrameSpec(), PadFrameKeys.read(PadFrameKeys.FULL_SCREEN, false, PadFrameSpec()) { store[it] })
        val overlayDefault = PadFrameSpec(width = 420, height = 460, opacity = 90, anchor = 8)
        assertEquals(overlayDefault, PadFrameKeys.read(PadFrameKeys.OVERLAY, true, overlayDefault) { store[it] })
    }

    @Test
    fun layoutKeysFollowTheSyncRule() {
        for (prefix in listOf(PadFrameKeys.FULL_SCREEN, PadFrameKeys.OVERLAY)) {
            for (landscape in listOf(true, false)) {
                for (key in PadFrameKeys.keys(prefix, landscape)) {
                    assertTrue(key, SyncedSettings.isSynced(key))
                    assertTrue(key, SettingsProfile.isFrameKey(key))
                }
            }
        }
        assertFalse(SettingsProfile.isFrameKey("touchpad_full_land_secret"))
        assertFalse(SettingsProfile.isFrameKey("touchpad_outside"))
        // The new settings rows are named so that they sync with the profile too.
        for (key in listOf(
            "touchpad_outside", "touchpad_style", "touchpad_border", "touchpad_corner_radius",
            "touchpad_feedback", "touchpad_buttons_size", "touchpad_scroll_side", "touchpad_scroll_width",
            "touchpad_scale_with_size"
        )) {
            assertTrue(key, SyncedSettings.isSynced(key))
        }
        // A stored layout travels with the profile; nothing is listed for one that is not stored.
        val stored = mapOf("touchpad_full_land_width" to 600, "touchpad_speed" to 120)
        val selected = SyncedSettings.select(stored, emptyMap())
        assertEquals(mapOf<String, Any>("touchpad_full_land_width" to 600), selected)
    }

    // endregion

    // region aspect presets

    @Test
    fun aspectRatios() {
        assertNull(PadAspect.FREE.ratio(1920, 1080))
        assertNull(PadAspect.FULL.ratio(1920, 1080))
        assertEquals(1.6f, PadAspect.R16_10.ratio(0, 0)!!, 0.0001f)
        assertEquals(16f / 9f, PadAspect.R16_9.ratio(0, 0)!!, 0.0001f)
        assertEquals(4f / 3f, PadAspect.R4_3.ratio(0, 0)!!, 0.0001f)
        assertEquals(2560f / 1440f, PadAspect.PC.ratio(2560, 1440)!!, 0.0001f)
        // Without a known PC screen size that choice has no shape to give.
        assertNull(PadAspect.PC.ratio(0, 0))
        assertNull(PadAspect.PC.ratio(1920, 0))
    }

    @Test
    fun aspectKeepsTheWidthWhereTheHeightFits() {
        val rect = PadLayout.Rect(100f, 100f, 580f, 200f)
        val shaped = PadGeometry.withAspect(rect, 1.6f, screen)
        assertEquals(480f, shaped.width, 0.01f)
        assertEquals(300f, shaped.height, 0.01f)
        // Centre kept.
        assertEquals(340f, (shaped.left + shaped.right) / 2f, 0.01f)
        assertEquals(150f, (shaped.top + shaped.bottom) / 2f, 0.01f)
    }

    @Test
    fun aspectShrinksToFitAndStaysOnScreen() {
        // Full width at 4:3 would be 750 tall on a 600 screen.
        val shaped = PadGeometry.withAspect(PadLayout.Rect(0f, 0f, 1000f, 600f), 4f / 3f, screen)
        assertEquals(600f, shaped.height, 0.01f)
        assertEquals(800f, shaped.width, 0.01f)
        assertEquals(4f / 3f, shaped.width / shaped.height, 0.001f)
        // Near the bottom edge the reshaped pad is pushed back inside.
        val low = PadGeometry.withAspect(PadLayout.Rect(0f, 500f, 320f, 600f), 1.6f, screen)
        assertRect(PadLayout.Rect(0f, 400f, 320f, 600f), low)
    }

    // endregion

    // region snapping

    @Test
    fun aPadCloseToAnAnchorSnapsOntoIt() {
        // 8 from the left edge and 6 from the bottom: both within the snap distance.
        val rect = PadLayout.Rect(8f, 294f, 508f, 594f)
        val spec = PadGeometry.spec(rect, screen, 100, 12f)
        assertEquals(6, spec.anchor)
        assertEquals(0, spec.x)
        assertEquals(0, spec.y)
        assertEquals(500, spec.width)
        assertEquals(500, spec.height)
        assertRect(PadLayout.Rect(0f, 300f, 500f, 600f), PadGeometry.frame(spec, screen, 100f, 80f))
    }

    @Test
    fun aPadCloseToTheCentreSnapsToTheCentre() {
        val spec = PadGeometry.spec(PadLayout.Rect(255f, 145f, 755f, 445f), screen, 100, 12f)
        assertEquals(4, spec.anchor)
        assertEquals(0, spec.x)
        assertEquals(0, spec.y)
    }

    @Test
    fun aPadAwayFromEveryAnchorKeepsItsPlace() {
        val rect = PadLayout.Rect(100f, 60f, 600f, 360f)
        val spec = PadGeometry.spec(rect, screen, 70, 12f)
        // Nearest anchors: the left edge (100 away) and the top edge (60 away).
        assertEquals(0, spec.anchor)
        assertEquals(100, spec.x)
        assertEquals(100, spec.y)
        assertEquals(70, spec.opacity)
        assertRect(rect, PadGeometry.frame(spec, screen, 100f, 80f), 1f)
    }

    @Test
    fun snappingWorksPerAxis() {
        // Right edge within reach, vertical position free.
        val spec = PadGeometry.spec(PadLayout.Rect(495f, 60f, 995f, 360f), screen, 100, 12f)
        assertEquals(2, spec.anchor % 3)
        assertEquals(0, spec.x)
        assertTrue(spec.y != 0)
    }

    @Test
    fun aFullSizePadIsStoredAsFull() {
        val spec = PadGeometry.spec(PadLayout.Rect(0f, 0f, 1000f, 600f), screen, 100, 12f)
        assertTrue(spec.isFull)
        assertEquals(0, spec.x)
        assertEquals(0, spec.y)
    }

    @Test
    fun aStoredLayoutSurvivesTheRoundTripWithinARoundingStep() {
        val area = PadGeometry.usable(2560f, 1500f, PadGeometry.Insets(left = 90f))
        val rect = PadLayout.Rect(700f, 333f, 1900f, 1083f)
        val back = PadGeometry.frame(PadGeometry.spec(rect, area, 100, 0f), area, 100f, 80f)
        // Thousandths of the area: at most a few pixels on a large screen.
        assertRect(rect, back, 3f)
    }

    // endregion

    // region resize by handle

    private val start = PadLayout.Rect(200f, 100f, 600f, 400f)

    @Test
    fun aCornerHandleMovesTwoEdgesAndLeavesTheOppositeCorner() {
        assertRect(
            PadLayout.Rect(200f, 100f, 650f, 430f),
            PadGeometry.resize(start, PadHandle.BOTTOM_RIGHT, 50f, 30f, screen, 100f, 80f)
        )
        assertRect(
            PadLayout.Rect(150f, 60f, 600f, 400f),
            PadGeometry.resize(start, PadHandle.TOP_LEFT, -50f, -40f, screen, 100f, 80f)
        )
    }

    @Test
    fun anEdgeHandleMovesOneEdge() {
        assertRect(
            PadLayout.Rect(200f, 100f, 700f, 400f),
            PadGeometry.resize(start, PadHandle.RIGHT, 100f, 999f, screen, 100f, 80f)
        )
        assertRect(
            PadLayout.Rect(200f, 50f, 600f, 400f),
            PadGeometry.resize(start, PadHandle.TOP, 999f, -50f, screen, 100f, 80f)
        )
    }

    @Test
    fun resizeStopsAtTheMinimumSize() {
        val squeezed = PadGeometry.resize(start, PadHandle.BOTTOM_RIGHT, -5000f, -5000f, screen, 100f, 80f)
        assertRect(PadLayout.Rect(200f, 100f, 300f, 180f), squeezed)
        val fromLeft = PadGeometry.resize(start, PadHandle.LEFT, 5000f, 0f, screen, 100f, 80f)
        assertRect(PadLayout.Rect(500f, 100f, 600f, 400f), fromLeft)
    }

    @Test
    fun resizeStopsAtTheScreenAndTheInsets() {
        val area = PadGeometry.usable(1000f, 600f, PadGeometry.Insets(left = 40f, bottom = 20f))
        assertRect(
            PadLayout.Rect(40f, 100f, 600f, 580f),
            PadGeometry.resize(start, PadHandle.BOTTOM_LEFT, -5000f, 5000f, area, 100f, 80f)
        )
        assertRect(
            PadLayout.Rect(200f, 0f, 1000f, 400f),
            PadGeometry.resize(start, PadHandle.TOP_RIGHT, 5000f, -5000f, area, 100f, 80f)
        )
    }

    @Test
    fun resizeWithAShapeKeepsTheShape() {
        // 16:10 from the corner: the width leads, the top-left corner stays.
        val corner = PadGeometry.resize(start, PadHandle.BOTTOM_RIGHT, 80f, 0f, screen, 100f, 80f, 1.6f)
        assertRect(PadLayout.Rect(200f, 100f, 680f, 400f), corner)
        // From the right edge the pad grows evenly above and below its middle.
        val edge = PadGeometry.resize(start, PadHandle.RIGHT, 80f, 0f, screen, 100f, 80f, 1.6f)
        assertRect(PadLayout.Rect(200f, 100f, 680f, 400f), edge)
        val wider = PadGeometry.resize(start, PadHandle.RIGHT, 240f, 0f, screen, 100f, 80f, 1.6f)
        assertEquals(1.6f, wider.width / wider.height, 0.001f)
        assertEquals(250f, (wider.top + wider.bottom) / 2f, 0.01f)
        // From the bottom edge the height leads.
        val bottom = PadGeometry.resize(start, PadHandle.BOTTOM, 0f, 100f, screen, 100f, 80f, 1.6f)
        assertEquals(400f, bottom.height, 0.01f)
        assertEquals(640f, bottom.width, 0.01f)
        assertEquals(100f, bottom.top, 0.01f)
        assertEquals(400f, (bottom.left + bottom.right) / 2f, 0.01f)
    }

    @Test
    fun resizeWithAShapeNeverLeavesTheScreenOrDropsBelowTheMinimum() {
        val big = PadGeometry.resize(start, PadHandle.BOTTOM_RIGHT, 5000f, 5000f, screen, 100f, 80f, 1.6f)
        assertEquals(1.6f, big.width / big.height, 0.001f)
        assertTrue(big.right <= 1000.01f && big.bottom <= 600.01f)
        assertEquals(200f, big.left, 0.01f)
        assertEquals(100f, big.top, 0.01f)
        val small = PadGeometry.resize(start, PadHandle.BOTTOM_RIGHT, -5000f, -5000f, screen, 100f, 80f, 1.6f)
        assertEquals(1.6f, small.width / small.height, 0.001f)
        assertTrue(small.width >= 99.99f && small.height >= 79.99f)
    }

    @Test
    fun handlesAreFoundByTouch() {
        assertEquals(PadHandle.TOP_LEFT, PadHandle.at(start, 205f, 96f, 30f))
        assertEquals(PadHandle.BOTTOM_RIGHT, PadHandle.at(start, 590f, 410f, 30f))
        assertEquals(PadHandle.RIGHT, PadHandle.at(start, 600f, 250f, 30f))
        assertEquals(PadHandle.TOP, PadHandle.at(start, 400f, 110f, 30f))
        // The middle of the pad is for moving it.
        assertNull(PadHandle.at(start, 400f, 250f, 30f))
        assertNull(PadHandle.at(start, 900f, 550f, 30f))
    }

    // endregion

    // region scale movement with pad size

    @Test
    fun movementIsIndependentOfPadSizeByDefault() {
        assertEquals(1f, PadGeometry.movementScale(false, 1000f, 600f, 1000f, 600f), 0f)
        assertEquals(1f, PadGeometry.movementScale(false, 1000f, 600f, 250f, 150f), 0f)
        assertEquals(1f, PadGeometry.movementScale(false, 1000f, 600f, 10f, 10f), 0f)
    }

    @Test
    fun scaledMovementGrowsAsThePadShrinks() {
        assertEquals(1f, PadGeometry.movementScale(true, 1000f, 600f, 1000f, 600f), 0.0001f)
        assertEquals(2f, PadGeometry.movementScale(true, 1000f, 600f, 500f, 300f), 0.0001f)
        // Limited, and never slower than a full-size pad.
        assertEquals(PadGeometry.MAX_MOVEMENT_SCALE, PadGeometry.movementScale(true, 1000f, 600f, 50f, 30f), 0.0001f)
        assertEquals(1f, PadGeometry.movementScale(true, 500f, 300f, 1000f, 600f), 0.0001f)
        // Nothing sensible to divide by: leave the speed alone.
        assertEquals(1f, PadGeometry.movementScale(true, 0f, 0f, 0f, 0f), 0f)
        assertEquals(1f, PadGeometry.movementScale(true, 1000f, 600f, 0f, 0f), 0f)
    }

    // endregion

    // region the area beside the pad

    @Test
    fun largestFreeBand() {
        // A pad in the top-left corner leaves most room below it.
        val pad = PadLayout.Rect(0f, 0f, 700f, 200f)
        assertRect(PadLayout.Rect(0f, 200f, 1000f, 600f), PadGeometry.largestBand(1000f, 600f, pad, 100f, 50f)!!)
        // A tall pad on the right leaves a column on the left.
        val tall = PadLayout.Rect(600f, 0f, 1000f, 600f)
        assertRect(PadLayout.Rect(0f, 0f, 600f, 600f), PadGeometry.largestBand(1000f, 600f, tall, 100f, 50f)!!)
        // Nothing large enough around a full-size pad.
        assertNull(PadGeometry.largestBand(1000f, 600f, PadLayout.Rect(0f, 0f, 1000f, 600f), 100f, 50f))
        assertNull(PadGeometry.largestBand(1000f, 600f, PadLayout.Rect(20f, 20f, 980f, 580f), 100f, 50f))
    }

    private val region = PadLayout.Rect(200f, 100f, 800f, 400f)

    private fun zones(
        strip: PadLayout.Strip = PadLayout.Strip.HIDDEN,
        scrollEdge: Float = 0f,
        scrollLeft: Boolean = false,
        leftHanded: Boolean = false,
        outside: PadZones.Outside = PadZones.Outside.NONE,
        region: PadLayout.Rect = this.region
    ) = PadZones.compute(1000f, 600f, region, strip, 76f, scrollEdge, scrollLeft, leftHanded, outside)

    @Test
    fun touchesBesideThePadBelongToNothing() {
        val z = zones()
        assertEquals(PadLayout.Zone.PAD, z.zoneAt(500f, 250f))
        assertEquals(PadLayout.Zone.PAD, z.zoneAt(200f, 100f))
        assertNull(z.zoneAt(100f, 250f))
        assertNull(z.zoneAt(500f, 50f))
        assertNull(z.zoneAt(800f, 250f))
        assertNull(z.zoneAt(500f, 400f))
        assertNull(z.zoneAt(900f, 550f))
    }

    @Test
    fun aFullSizeRegionMatchesThePlainPadLayout() {
        val whole = PadLayout.Rect(0f, 0f, 1000f, 600f)
        val z = zones(strip = PadLayout.Strip.BOTTOM, scrollEdge = 48f, region = whole)
        val plain = PadLayout(1000f, 600f, PadLayout.Strip.BOTTOM, 76f, 48f)
        assertRect(plain.pad, z.pad)
        assertRect(plain.scroll!!, z.scroll!!)
        assertEquals(plain.buttons.map { it.first }, z.buttons.map { it.first })
        for (i in plain.buttons.indices) assertRect(plain.buttons[i].second, z.buttons[i].second)
        for ((x, y) in listOf(10f to 10f, 990f to 300f, 100f to 590f, 500f to 590f, 900f to 590f, 500f to 300f)) {
            assertEquals(plain.zoneAt(x, y), z.zoneAt(x, y))
        }
        assertFalse(z.buttonsOutside)
        assertFalse(z.scrollOutside)
    }

    @Test
    fun stripsAreCutFromTheRegionByDefault() {
        val z = zones(strip = PadLayout.Strip.BOTTOM, scrollEdge = 48f)
        assertRect(PadLayout.Rect(200f, 100f, 800f, 324f), z.pad)
        assertRect(PadLayout.Rect(752f, 100f, 800f, 324f), z.scroll!!)
        assertEquals(PadLayout.Zone.LEFT, z.zoneAt(250f, 380f))
        assertEquals(PadLayout.Zone.MIDDLE, z.zoneAt(500f, 380f))
        assertEquals(PadLayout.Zone.RIGHT, z.zoneAt(750f, 380f))
        assertEquals(PadLayout.Zone.SCROLL, z.zoneAt(790f, 200f))
        assertNull(z.zoneAt(500f, 450f))
    }

    @Test
    fun theButtonStripCanStandBesideThePad() {
        val z = zones(strip = PadLayout.Strip.BOTTOM, outside = PadZones.Outside.BUTTONS)
        assertTrue(z.buttonsOutside)
        // The pad keeps its whole region; the strip is below it, as wide as the pad.
        assertRect(region, z.pad)
        assertEquals(PadLayout.Zone.LEFT, z.zoneAt(250f, 450f))
        assertEquals(PadLayout.Zone.MIDDLE, z.zoneAt(500f, 450f))
        assertEquals(PadLayout.Zone.RIGHT, z.zoneAt(750f, 450f))
        assertEquals(PadLayout.Zone.PAD, z.zoneAt(250f, 390f))
        assertNull(z.zoneAt(250f, 480f))
        assertNull(z.zoneAt(100f, 450f))
        // A hidden strip is shown along the bottom when it is asked for beside the pad.
        val hidden = zones(outside = PadZones.Outside.BUTTONS)
        assertEquals(3, hidden.buttons.size)
        assertEquals(PadLayout.Zone.LEFT, hidden.zoneAt(250f, 450f))
        // Left-handed: the order is reversed.
        val left = zones(strip = PadLayout.Strip.RIGHT, leftHanded = true, outside = PadZones.Outside.BUTTONS)
        assertEquals(PadLayout.Zone.RIGHT, left.zoneAt(850f, 120f))
        assertEquals(PadLayout.Zone.LEFT, left.zoneAt(850f, 390f))
    }

    @Test
    fun aStripWithNoRoomBesideThePadStaysInside() {
        val low = PadLayout.Rect(200f, 100f, 800f, 590f)
        val z = zones(strip = PadLayout.Strip.BOTTOM, outside = PadZones.Outside.BUTTONS, region = low)
        assertFalse(z.buttonsOutside)
        assertEquals(PadLayout.Zone.LEFT, z.zoneAt(250f, 580f))
        assertEquals(590f - 76f, z.pad.bottom, 0.01f)
        val wide = PadLayout.Rect(200f, 100f, 990f, 400f)
        val s = zones(scrollEdge = 48f, outside = PadZones.Outside.SCROLL, region = wide)
        assertFalse(s.scrollOutside)
        assertRect(PadLayout.Rect(942f, 100f, 990f, 400f), s.scroll!!)
    }

    @Test
    fun theScrollStripCanStandBesideThePad() {
        val right = zones(scrollEdge = 48f, outside = PadZones.Outside.SCROLL)
        assertTrue(right.scrollOutside)
        assertRect(region, right.pad)
        assertRect(PadLayout.Rect(800f, 100f, 848f, 400f), right.scroll!!)
        assertEquals(PadLayout.Zone.SCROLL, right.zoneAt(820f, 200f))
        assertEquals(PadLayout.Zone.PAD, right.zoneAt(790f, 200f))
        val left = zones(scrollEdge = 48f, scrollLeft = true, outside = PadZones.Outside.SCROLL)
        assertRect(PadLayout.Rect(152f, 100f, 200f, 400f), left.scroll!!)
        // Inside the pad the chosen side is honoured as well.
        val inside = zones(scrollEdge = 48f, scrollLeft = true)
        assertRect(PadLayout.Rect(200f, 100f, 248f, 400f), inside.scroll!!)
    }

    @Test
    fun scrollSideSetting() {
        assertFalse(PadZones.ScrollSide.of("auto").isLeft(leftHanded = false))
        assertTrue(PadZones.ScrollSide.of("auto").isLeft(leftHanded = true))
        assertTrue(PadZones.ScrollSide.of("left").isLeft(leftHanded = false))
        assertFalse(PadZones.ScrollSide.of("right").isLeft(leftHanded = true))
        assertEquals(PadZones.ScrollSide.AUTO, PadZones.ScrollSide.of(null))
        assertEquals(PadZones.Outside.NONE, PadZones.Outside.of(null))
        assertEquals(PadZones.Outside.NONE, PadZones.Outside.of("nonsense"))
        assertEquals(PadZones.Outside.KEYBOARD, PadZones.Outside.of("keyboard"))
    }

    @Test
    fun thePadLayoutDefersToItsZones() {
        val z = zones(strip = PadLayout.Strip.BOTTOM, outside = PadZones.Outside.BUTTONS)
        val layout = PadLayout(1000f, 600f, PadLayout.Strip.BOTTOM, 76f, zones = z)
        assertEquals(PadLayout.Zone.LEFT, layout.zoneAt(250f, 450f))
        assertEquals(PadLayout.Zone.PAD, layout.zoneAt(500f, 250f))
        // Without zones the bottom strip of the whole surface would be hit here.
        assertEquals(PadLayout.Zone.PAD, layout.zoneAt(500f, 390f))
        assertNotNull(PadLayout(1000f, 600f).zoneAt(5f, 5f))
    }

    // endregion

    // region dependent settings

    @Test
    fun dependentRowsAreInUseOnlyWithWhatTheyDependOn() {
        val off = TouchpadLayoutPrefs.state("hidden", "none", scrollStrip = false, edgeScroll = false, style = "motif")
        assertFalse(off.buttonsSize)
        assertFalse(off.scrollSide)
        assertFalse(off.scrollWidth)
        assertTrue(off.border)
        assertTrue(TouchpadLayoutPrefs.state("bottom", "none", false, false, "motif").buttonsSize)
        assertTrue(TouchpadLayoutPrefs.state("hidden", "buttons", false, false, "motif").buttonsSize)
        val edge = TouchpadLayoutPrefs.state("hidden", "none", scrollStrip = false, edgeScroll = true, style = "grid")
        assertTrue(edge.scrollSide)
        assertFalse(edge.scrollWidth)
        val strip = TouchpadLayoutPrefs.state("hidden", "none", scrollStrip = true, edgeScroll = false, style = "dark")
        assertTrue(strip.scrollSide && strip.scrollWidth)
        assertTrue(TouchpadLayoutPrefs.state("hidden", "scroll", false, false, "motif").scrollWidth)
        assertFalse(TouchpadLayoutPrefs.state("hidden", "none", false, false, "outline").border)
    }

    // endregion
}
