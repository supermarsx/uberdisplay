package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.PenMath
import com.supermarsx.uberdisplay.picture.PictureAnchor
import com.supermarsx.uberdisplay.picture.PictureGeometry
import com.supermarsx.uberdisplay.picture.PictureInput
import com.supermarsx.uberdisplay.picture.PictureMode
import com.supermarsx.uberdisplay.picture.PicturePoint
import com.supermarsx.uberdisplay.picture.PictureRect
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

class PictureGeometryTest {
    private val max = PictureRect.WIRE_MAX

    // A 16:9 picture on a 5:3 screen, held both ways, and a tall picture on the same screen.
    private fun wideOnLandscape(mode: PictureMode, anchor: PictureAnchor = PictureAnchor.CENTER, zoom: Float = 1f, panX: Float = 0f, panY: Float = 0f) =
        PictureGeometry(1920, 1080, 2000, 1200, mode, anchor, zoom, panX, panY)

    private fun wideOnPortrait(mode: PictureMode, anchor: PictureAnchor = PictureAnchor.CENTER, zoom: Float = 1f, panX: Float = 0f, panY: Float = 0f) =
        PictureGeometry(1920, 1080, 1200, 2000, mode, anchor, zoom, panX, panY)

    private fun tallOnLandscape(mode: PictureMode, anchor: PictureAnchor = PictureAnchor.CENTER, zoom: Float = 1f, panX: Float = 0f, panY: Float = 0f) =
        PictureGeometry(1080, 1920, 2000, 1200, mode, anchor, zoom, panX, panY)

    private fun tallOnPortrait(mode: PictureMode, anchor: PictureAnchor = PictureAnchor.CENTER, zoom: Float = 1f, panX: Float = 0f, panY: Float = 0f) =
        PictureGeometry(1080, 1920, 1200, 2000, mode, anchor, zoom, panX, panY)

    private fun assertProportions(g: PictureGeometry) {
        val want = g.pictureWidth.toDouble() / g.pictureHeight
        val got = g.rect.width.toDouble() / g.rect.height
        assertEquals("proportions of ${g.rect}", want, got, want * 0.002)
    }

    private fun assertNear(expected: Int, actual: Int, tolerance: Int = 40) {
        assertTrue("expected about $expected, got $actual", abs(expected - actual) <= tolerance)
    }

    @Test
    fun fitShowsTheWholePictureCentredWithBars() {
        val landscape = wideOnLandscape(PictureMode.FIT)
        assertEquals(PictureRect(0, 37, 2000, 1125), landscape.rect)
        val portrait = wideOnPortrait(PictureMode.FIT)
        assertEquals(PictureRect(0, 662, 1200, 675), portrait.rect)
        val tall = tallOnLandscape(PictureMode.FIT)
        assertEquals(PictureRect(662, 0, 675, 1200), tall.rect)
        val tallPortrait = tallOnPortrait(PictureMode.FIT)
        assertEquals(PictureRect(37, 0, 1125, 2000), tallPortrait.rect)
        for (g in listOf(landscape, portrait, tall, tallPortrait)) {
            assertProportions(g)
            // Nothing overflows the view.
            assertTrue(g.rect.left >= 0 && g.rect.top >= 0)
            assertTrue(g.rect.right <= g.viewWidth && g.rect.bottom <= g.viewHeight)
            assertEquals(0f, g.maxPanX, 0f)
            assertEquals(0f, g.maxPanY, 0f)
        }
    }

    @Test
    fun fitIgnoresZoomAndPan() {
        assertEquals(wideOnLandscape(PictureMode.FIT).rect, wideOnLandscape(PictureMode.FIT, zoom = 2f, panX = 300f, panY = -300f).rect)
        assertEquals(1f, wideOnLandscape(PictureMode.FILL, zoom = 2f).zoom, 0f)
    }

    @Test
    fun fitAnchorsToAnEdgeAlongTheDirectionWithBars() {
        assertEquals(0, wideOnLandscape(PictureMode.FIT, PictureAnchor.TOP).rect.top)
        assertEquals(1200, wideOnLandscape(PictureMode.FIT, PictureAnchor.BOTTOM).rect.bottom)
        // The bars are above and below, so a side anchor leaves the picture centred.
        assertEquals(37, wideOnLandscape(PictureMode.FIT, PictureAnchor.LEFT).rect.top)
        assertEquals(0, wideOnLandscape(PictureMode.FIT, PictureAnchor.RIGHT).rect.left)

        assertEquals(0, wideOnPortrait(PictureMode.FIT, PictureAnchor.TOP).rect.top)
        assertEquals(2000, wideOnPortrait(PictureMode.FIT, PictureAnchor.BOTTOM).rect.bottom)

        assertEquals(0, tallOnLandscape(PictureMode.FIT, PictureAnchor.LEFT).rect.left)
        assertEquals(2000, tallOnLandscape(PictureMode.FIT, PictureAnchor.RIGHT).rect.right)
        assertEquals(662, tallOnLandscape(PictureMode.FIT, PictureAnchor.TOP).rect.left)

        assertEquals(0, tallOnPortrait(PictureMode.FIT, PictureAnchor.LEFT).rect.left)
        assertEquals(1200, tallOnPortrait(PictureMode.FIT, PictureAnchor.RIGHT).rect.right)
    }

    @Test
    fun fitMapsTheCornersOfThePictureNotOfTheView() {
        val g = wideOnPortrait(PictureMode.FIT)
        assertEquals(PicturePoint(0, 0), g.normalized(0f, 662f))
        assertEquals(PicturePoint(max, max), g.normalized(1200f, 1337f))
        val centre = g.normalized(600f, 999.5f)!!
        assertNear(max / 2, centre.x)
        assertNear(max / 2, centre.y)
        // The bars are not part of the picture.
        assertNull(g.normalized(600f, 100f))
        assertNull(g.normalized(600f, 1900f))
        assertNull(g.normalized(600f, 661f))
        // A stroke that leaves the picture stays on its edge.
        assertEquals(PicturePoint(max / 2, 0), g.clamped(600f, 100f).let { PicturePoint(max / 2, it.y) })
        assertEquals(0, g.clamped(600f, 100f).y)
        assertEquals(max, g.clamped(600f, 1900f).y)
        assertEquals(0, g.clamped(-50f, 1000f).x)
        assertEquals(max, g.clamped(5000f, 1000f).x)

        val tall = tallOnLandscape(PictureMode.FIT, PictureAnchor.RIGHT)
        assertEquals(PicturePoint(0, 0), tall.normalized(1325f, 0f))
        assertEquals(PicturePoint(max, max), tall.normalized(2000f, 1200f))
        assertNull(tall.normalized(1324f, 600f))
    }

    @Test
    fun fillCoversTheViewAndCropsEvenly() {
        for (g in listOf(
            wideOnLandscape(PictureMode.FILL), wideOnPortrait(PictureMode.FILL),
            tallOnLandscape(PictureMode.FILL), tallOnPortrait(PictureMode.FILL),
            // The anchor does not move a cropped picture.
            wideOnPortrait(PictureMode.FILL, PictureAnchor.LEFT, panX = 500f)
        )) {
            assertProportions(g)
            assertTrue(g.rect.left <= 0 && g.rect.top <= 0)
            assertTrue(g.rect.right >= g.viewWidth && g.rect.bottom >= g.viewHeight)
            // The same amount is cut off on both sides, to the pixel.
            assertTrue(abs(-g.rect.left - (g.rect.right - g.viewWidth)) <= 1)
            assertTrue(abs(-g.rect.top - (g.rect.bottom - g.viewHeight)) <= 1)
            assertEquals(0f, g.maxPanX, 0f)
            assertEquals(0f, g.maxPanY, 0f)
            // The centre of the view is the centre of the picture.
            val centre = g.normalized(g.viewWidth / 2f, g.viewHeight / 2f)!!
            assertNear(max / 2, centre.x)
            assertNear(max / 2, centre.y)
        }
        assertEquals(PictureRect(-66, 0, 2133, 1200), wideOnLandscape(PictureMode.FILL).rect)
        assertEquals(PictureRect(-1178, 0, 3556, 2000), wideOnPortrait(PictureMode.FILL).rect)
    }

    @Test
    fun fillMapsTheVisiblePartOnly() {
        val g = wideOnPortrait(PictureMode.FILL)
        // The left edge of the view is about a third of the way into the picture.
        val left = g.normalized(0f, 0f)!!
        assertNear((1178.0 / 3556 * max).toInt(), left.x)
        assertEquals(0, left.y)
        val right = g.normalized(1200f, 2000f)!!
        assertNear((2378.0 / 3556 * max).toInt(), right.x)
        assertEquals(max, right.y)
    }

    @Test
    fun stretchFillsTheViewExactly() {
        for (g in listOf(
            wideOnLandscape(PictureMode.STRETCH), wideOnPortrait(PictureMode.STRETCH),
            tallOnLandscape(PictureMode.STRETCH), tallOnPortrait(PictureMode.STRETCH, PictureAnchor.BOTTOM, 2f, 50f, 50f)
        )) {
            assertEquals(PictureRect(0, 0, g.viewWidth, g.viewHeight), g.rect)
            assertEquals(PicturePoint(0, 0), g.normalized(0f, 0f))
            assertEquals(PicturePoint(max, max), g.normalized(g.viewWidth.toFloat(), g.viewHeight.toFloat()))
            // The old whole-view arithmetic, value for value.
            assertEquals(PenMath.normalize(333f, g.viewWidth, 0f), g.rect.wireX(333f))
            assertEquals(PenMath.normalize(777f, g.viewHeight, 0.1f), g.rect.wireY(777f, 0.1f))
        }
    }

    @Test
    fun zoomAtOneHundredPercentIsFit() {
        for (anchor in PictureAnchor.values()) {
            assertEquals(wideOnLandscape(PictureMode.FIT, anchor).rect, wideOnLandscape(PictureMode.ZOOM, anchor, 1f, 400f, 400f).rect)
            assertEquals(wideOnPortrait(PictureMode.FIT, anchor).rect, wideOnPortrait(PictureMode.ZOOM, anchor, 1f).rect)
            assertEquals(tallOnLandscape(PictureMode.FIT, anchor).rect, tallOnLandscape(PictureMode.ZOOM, anchor, 1f).rect)
            assertEquals(tallOnPortrait(PictureMode.FIT, anchor).rect, tallOnPortrait(PictureMode.ZOOM, anchor, 1f).rect)
        }
    }

    @Test
    fun zoomEnlargesAboutTheCentreAndKeepsProportions() {
        val g = wideOnLandscape(PictureMode.ZOOM, zoom = 2f)
        assertEquals(PictureRect(-1000, -525, 4000, 2250), g.rect)
        assertEquals(1000f, g.maxPanX, 0f)
        assertEquals(525f, g.maxPanY, 0f)
        assertProportions(g)
        val centre = g.normalized(1000f, 600f)!!
        assertNear(max / 2, centre.x)
        assertNear(max / 2, centre.y)
        // The view corners show the middle half of the picture.
        assertNear(max / 4, g.normalized(0f, 600f)!!.x)
        assertNear(max * 3 / 4, g.normalized(2000f, 600f)!!.x)

        for (zoom in floatArrayOf(1.25f, 1.5f, 2f)) {
            for (z in listOf(
                wideOnLandscape(PictureMode.ZOOM, zoom = zoom), wideOnPortrait(PictureMode.ZOOM, zoom = zoom),
                tallOnLandscape(PictureMode.ZOOM, zoom = zoom), tallOnPortrait(PictureMode.ZOOM, zoom = zoom)
            )) {
                assertProportions(z)
                assertEquals(zoom, z.zoom, 0f)
            }
        }
    }

    @Test
    fun zoomPansWithinLimitsSoThePictureStaysOnScreen() {
        val g = wideOnLandscape(PictureMode.ZOOM, zoom = 2f, panX = 300f, panY = -100f)
        assertEquals(PictureRect(-700, -625, 4000, 2250), g.rect)
        assertEquals(300f, g.panX, 0f)
        assertEquals(-100f, g.panY, 0f)

        // Dragged far past every limit: the picture still covers the view.
        val far = wideOnLandscape(PictureMode.ZOOM, zoom = 2f, panX = 99999f, panY = -99999f)
        assertEquals(1000f, far.panX, 0f)
        assertEquals(-525f, far.panY, 0f)
        assertEquals(0, far.rect.left)
        assertEquals(1200, far.rect.bottom)
        val other = wideOnLandscape(PictureMode.ZOOM, zoom = 2f, panX = -99999f, panY = 99999f)
        assertEquals(2000, other.rect.right)
        assertEquals(0, other.rect.top)

        // At the left limit the left edge of the view is the left edge of the picture.
        assertEquals(PicturePoint(0, max), far.normalized(0f, 1200f))
        assertEquals(PicturePoint(max, 0), other.normalized(2000f, 0f))

        val moved = g.pannedBy(-50f, 25f)
        assertEquals(250f, moved.panX, 0f)
        assertEquals(-75f, moved.panY, 0f)
        assertEquals(1000f, g.pannedBy(5000f, 0f).panX, 0f)
    }

    @Test
    fun zoomDoesNotPanAlongADirectionWithBars() {
        // 125 % of a wide picture on a portrait screen: wider than the view, still shorter.
        val g = wideOnPortrait(PictureMode.ZOOM, zoom = 1.25f, panX = 40f, panY = 500f)
        assertEquals(1500, g.rect.width)
        assertEquals(844, g.rect.height)
        assertEquals(150f, g.maxPanX, 0f)
        assertEquals(0f, g.maxPanY, 0f)
        assertEquals(0f, g.panY, 0f)
        assertEquals(-110, g.rect.left)
        assertEquals((2000 - 844) / 2, g.rect.top)
        // There the anchor still applies.
        assertEquals(0, wideOnPortrait(PictureMode.ZOOM, PictureAnchor.TOP, 1.25f).rect.top)
        assertEquals(2000, wideOnPortrait(PictureMode.ZOOM, PictureAnchor.BOTTOM, 1.25f).rect.bottom)
        assertNull(g.normalized(600f, 100f))
        assertNotNull(g.normalized(600f, 1000f))

        val tall = tallOnLandscape(PictureMode.ZOOM, PictureAnchor.LEFT, 1.5f, panX = 300f, panY = 9999f)
        assertEquals(0, tall.rect.left)
        assertEquals(0f, tall.panX, 0f)
        assertEquals(0, tall.rect.top)
        assertEquals(300f, tall.maxPanY, 0f)
    }

    @Test
    fun zoomIsLimitedAndTheStepsCycle() {
        assertEquals(PictureGeometry.MAX_ZOOM, wideOnLandscape(PictureMode.ZOOM, zoom = 50f).zoom, 0f)
        assertEquals(1f, wideOnLandscape(PictureMode.ZOOM, zoom = 0.2f).zoom, 0f)
        assertEquals(1f, wideOnLandscape(PictureMode.ZOOM, zoom = Float.NaN).zoom, 0f)
        assertEquals(wideOnLandscape(PictureMode.ZOOM, zoom = 2f).rect, wideOnLandscape(PictureMode.ZOOM, zoom = 2f, panX = Float.NaN, panY = Float.NaN).rect)
        assertEquals(125, PictureGeometry.nextStep(100))
        assertEquals(150, PictureGeometry.nextStep(125))
        assertEquals(150, PictureGeometry.nextStep(140))
        assertEquals(200, PictureGeometry.nextStep(150))
        assertEquals(100, PictureGeometry.nextStep(200))
        assertEquals(100, PictureGeometry.nextStep(320))
        assertEquals(1.25f, PictureGeometry.zoomOf("125"), 0f)
        assertEquals(1f, PictureGeometry.zoomOf(null), 0f)
        assertEquals(1f, PictureGeometry.zoomOf("x"), 0f)
    }

    @Test
    fun zoomAboutAPointKeepsThatPartOfThePictureThere() {
        val start = wideOnLandscape(PictureMode.ZOOM, zoom = 1.5f, panX = 100f, panY = 50f)
        val before = start.normalized(1400f, 500f)!!
        val zoomed = start.zoomedAbout(2.5f, 1400f, 500f)
        assertEquals(2.5f, zoomed.zoom, 0f)
        val after = zoomed.normalized(1400f, 500f)!!
        assertNear(before.x, after.x, 60)
        assertNear(before.y, after.y, 60)
        // Zooming out about a corner cannot pull the picture off the screen.
        val out = zoomed.zoomedAbout(1.1f, 0f, 0f)
        assertTrue(out.rect.left <= 0 && out.rect.right >= 2000)
        assertTrue(abs(out.panX) <= out.maxPanX)
    }

    @Test
    fun modeAndAnchorNamesAreRead() {
        assertEquals(PictureMode.FIT, PictureMode.of(null))
        assertEquals(PictureMode.FIT, PictureMode.of("nonsense"))
        assertEquals(PictureMode.FILL, PictureMode.of("fill"))
        assertEquals(PictureMode.ZOOM, PictureMode.of("zoom"))
        assertEquals(PictureMode.STRETCH, PictureMode.of("stretch"))
        assertEquals(PictureAnchor.CENTER, PictureAnchor.of(null))
        assertEquals(PictureAnchor.BOTTOM, PictureAnchor.of("bottom"))
    }

    @Test
    fun unknownSizesFallBackToTheWholeView() {
        for (mode in PictureMode.values()) {
            val noPicture = PictureGeometry(0, 0, 2000, 1200, mode, PictureAnchor.TOP, 2f, 10f, 10f)
            assertFalse(noPicture.valid)
            assertEquals(PictureRect(0, 0, 2000, 1200), noPicture.rect)
            assertEquals(PicturePoint(max, max), noPicture.normalized(2000f, 1200f))
            assertEquals(0f, noPicture.maxPanX, 0f)

            assertEquals(PictureRect(0, 0, 2000, 1200), PictureGeometry(1920, 0, 2000, 1200, mode).rect)
            assertEquals(PictureRect(0, 0, 2000, 1200), PictureGeometry(-5, 1080, 2000, 1200, mode).rect)

            val noView = PictureGeometry(1920, 1080, 0, 0, mode)
            assertFalse(noView.valid)
            assertTrue(noView.rect.isEmpty)
            assertNull(noView.normalized(0f, 0f))
            assertEquals(PicturePoint(0, 0), noView.clamped(10f, 10f))
            assertTrue(PictureGeometry(1920, 1080, 2000, 0, mode).rect.isEmpty)
            assertTrue(PictureGeometry(1920, 1080, -1, 1200, mode).rect.isEmpty)
        }
    }

    @Test
    fun extremeShapesNeverCollapseToNothing() {
        val sliver = PictureGeometry(10000, 1, 100, 100, PictureMode.FIT)
        assertEquals(100, sliver.rect.width)
        assertEquals(1, sliver.rect.height)
        val tiny = PictureGeometry(1, 1, 1, 1, PictureMode.ZOOM, zoom = 2f)
        assertEquals(2, tiny.rect.width)
        assertFalse(PictureGeometry(1, 10000, 100, 100, PictureMode.FILL).rect.isEmpty)
    }

    @Test
    fun penMarginsApplyInsideThePicture() {
        val g = wideOnPortrait(PictureMode.FIT)
        // 10 % of the picture's height (67.5 px) is unused at the top and at the bottom.
        assertEquals(0, g.rect.wireY(662f + 67.5f, 0.1f))
        assertEquals(0, g.rect.wireY(662f, 0.1f))
        assertEquals(max, g.rect.wireY(1337f - 67.5f, 0.1f))
        assertNear(max / 2, g.rect.wireY(999.5f, 0.1f))
        assertEquals(0, g.rect.wireX(120f, 0.1f))
        assertEquals(max, g.rect.wireX(1080f, 0.1f))
    }

    @Test
    fun rectanglesBlendForTheModeAnimation() {
        val from = PictureRect(0, 100, 1000, 500)
        val to = PictureRect(-200, 0, 1400, 700)
        assertEquals(from, from.lerp(to, 0f))
        assertEquals(to, from.lerp(to, 1f))
        assertEquals(to, from.lerp(to, 7f))
        assertEquals(PictureRect(-100, 50, 1200, 600), from.lerp(to, 0.5f))
    }

    @Test
    fun inputUsesTheWholeViewUntilThereIsAPicture() {
        val input = PictureInput()
        assertTrue(input.contains(5f, 5f))
        assertEquals(PenMath.normalize(500f, 1000, 0f), input.wireX(500f, 1000, 0f))
        assertEquals(PenMath.normalize(50f, 1000, 0.1f), input.wireY(50f, 1000, 0.1f))
        assertTrue(input.pointerDown(0, 5f, 5f))
        assertTrue(input.accepts(0))
    }

    @Test
    fun inputSendsOnlyPointersThatStartedOnThePicture() {
        val input = PictureInput()
        input.rect = wideOnPortrait(PictureMode.FIT).rect
        // The view size passed in no longer matters.
        assertEquals(0, input.wireY(662f, 2000, 0f))
        assertEquals(max, input.wireY(1337f, 2000, 0f))
        assertEquals(max, input.wireX(1200f, 1200, 0f))

        assertFalse(input.pointerDown(0, 600f, 100f))
        assertFalse(input.accepts(0))
        assertTrue(input.pointerDown(1, 600f, 1000f))
        assertTrue(input.accepts(1))
        // A pointer that started on the picture and left it is still sent, on the edge.
        assertEquals(0, input.wireY(100f, 2000, 0f))
        assertEquals(max, input.wireY(1999f, 2000, 0f))
        // The id is free again after a lift; the next finger with it is judged afresh.
        assertTrue(input.pointerDown(0, 600f, 900f))
        assertTrue(input.accepts(0))
        input.reset()
        assertFalse(input.accepts(0))
        assertFalse(input.accepts(1))
    }
}
