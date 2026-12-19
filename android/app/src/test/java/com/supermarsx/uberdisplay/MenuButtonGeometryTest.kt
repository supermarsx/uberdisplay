package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.MenuButtonGeometry
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Anchor
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Box
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Corners
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Edge
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Insets
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Opens
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Placement
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Point
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Screen
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Size
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MenuButtonGeometryTest {
    private val plain = Screen(2000, 1200, margin = 10)
    private val button = Size(100, 50)

    @Test
    fun anchorsSitAtTheCornersAndEdgeMidpoints() {
        assertEquals(Point(10, 10), MenuButtonGeometry.place(plain, button, Placement(Anchor.TOP_LEFT)))
        assertEquals(Point(950, 10), MenuButtonGeometry.place(plain, button, Placement(Anchor.TOP)))
        assertEquals(Point(1890, 10), MenuButtonGeometry.place(plain, button, Placement(Anchor.TOP_RIGHT)))
        assertEquals(Point(10, 575), MenuButtonGeometry.place(plain, button, Placement(Anchor.LEFT)))
        assertEquals(Point(1890, 575), MenuButtonGeometry.place(plain, button, Placement(Anchor.RIGHT)))
        assertEquals(Point(10, 1140), MenuButtonGeometry.place(plain, button, Placement(Anchor.BOTTOM_LEFT)))
        assertEquals(Point(950, 1140), MenuButtonGeometry.place(plain, button, Placement(Anchor.BOTTOM)))
        assertEquals(Point(1890, 1140), MenuButtonGeometry.place(plain, button, Placement(Anchor.BOTTOM_RIGHT)))
    }

    @Test
    fun theDefaultPlaceIsTheTopCentre() {
        assertEquals(Anchor.TOP, Placement.DEFAULT.anchor)
        assertEquals(Placement.DEFAULT, Placement.decode(null))
        assertEquals(Placement.DEFAULT, Placement.decode(""))
        assertEquals(Placement.DEFAULT, Placement.decode("nonsense"))
        assertEquals(Placement.DEFAULT, Placement.decode("free:1,"))
    }

    @Test
    fun placementsSurviveBeingStored() {
        for (anchor in Anchor.values()) {
            assertEquals(Placement(anchor), Placement.decode(Placement(anchor).encode()))
        }
        val free = Placement(null, 0.25f, 0.8f)
        val back = Placement.decode(free.encode())
        assertEquals(null, back.anchor)
        assertEquals(0.25f, back.fx, 0.0001f)
        assertEquals(0.8f, back.fy, 0.0001f)
        // Values outside the screen are pulled back in.
        assertEquals(1f, Placement.decode("free:20000,-5").fx, 0f)
        assertEquals(0f, Placement.decode("free:20000,-5").fy, 0f)
    }

    @Test
    fun insetsMoveEveryAnchorInward() {
        // A cutout on the left, a gesture area at the bottom.
        val screen = Screen(2000, 1200, Insets(left = 80, bottom = 40), margin = 10)
        assertEquals(Point(90, 10), MenuButtonGeometry.place(screen, button, Placement(Anchor.TOP_LEFT)))
        assertEquals(Point(90, 1100), MenuButtonGeometry.place(screen, button, Placement(Anchor.BOTTOM_LEFT)))
        assertEquals(Point(1890, 1100), MenuButtonGeometry.place(screen, button, Placement(Anchor.BOTTOM_RIGHT)))
        // The midpoints are the middle of the room that is left.
        assertEquals(Point(990, 10), MenuButtonGeometry.place(screen, button, Placement(Anchor.TOP)))
    }

    @Test
    fun aDraggedButtonStaysInsideTheInsets() {
        val screen = Screen(2000, 1200, Insets(30, 60, 30, 40), margin = 10)
        assertEquals(Point(40, 70), MenuButtonGeometry.clamp(screen, button, -500, -500))
        assertEquals(Point(1860, 1100), MenuButtonGeometry.clamp(screen, button, 5000, 5000))
        assertEquals(Point(700, 300), MenuButtonGeometry.clamp(screen, button, 700, 300))
    }

    @Test
    fun roundedCornersPushTheButtonInsideTheArc() {
        val screen = Screen(2000, 1200, corners = Corners(120, 120, 120, 120), margin = 0)
        val radius = 120.0
        val topLeft = MenuButtonGeometry.place(screen, button, Placement(Anchor.TOP_LEFT))
        assertTrue(topLeft.x > 0 && topLeft.x == topLeft.y)
        assertInsideArc(radius, radius - topLeft.x, radius - topLeft.y)
        val bottomRight = MenuButtonGeometry.place(screen, button, Placement(Anchor.BOTTOM_RIGHT))
        val dx = 2000 - (bottomRight.x + button.width)
        val dy = 1200 - (bottomRight.y + button.height)
        assertTrue(dx > 0 && dx == dy)
        assertInsideArc(radius, radius - dx, radius - dy)
        // Not pushed further than needed: one pixel back out is outside the arc.
        val a = radius - (topLeft.x - 1)
        assertTrue(a * a * 2 > radius * radius)
        // The edge midpoints are nowhere near a corner and do not move.
        assertEquals(Point(950, 0), MenuButtonGeometry.place(screen, button, Placement(Anchor.TOP)))
        // Dragging into a corner is held back the same way.
        assertEquals(topLeft, MenuButtonGeometry.clamp(screen, button, -50, -50))
    }

    private fun assertInsideArc(radius: Double, a: Double, b: Double) {
        assertTrue("corner sticks out of the arc", a * a + b * b <= radius * radius)
    }

    @Test
    fun cornerShiftIsZeroForSquareCornersAndPointsAlreadyInside() {
        assertEquals(0, MenuButtonGeometry.cornerShift(0, 0, 0))
        assertEquals(0, MenuButtonGeometry.cornerShift(100, 100, 0))
        assertEquals(0, MenuButtonGeometry.cornerShift(100, 40, 40))
        assertEquals(30, MenuButtonGeometry.cornerShift(100, 0, 0))
    }

    @Test
    fun aDropSnapsToTheNearestAnchor() {
        assertEquals(Anchor.TOP_LEFT, MenuButtonGeometry.drop(plain, button, 200, 150, snap = true).anchor)
        assertEquals(Anchor.TOP, MenuButtonGeometry.drop(plain, button, 800, 200, snap = true).anchor)
        assertEquals(Anchor.RIGHT, MenuButtonGeometry.drop(plain, button, 1700, 500, snap = true).anchor)
        assertEquals(Anchor.LEFT, MenuButtonGeometry.drop(plain, button, 300, 600, snap = true).anchor)
        assertEquals(Anchor.BOTTOM, MenuButtonGeometry.drop(plain, button, 1000, 1000, snap = true).anchor)
        assertEquals(Anchor.BOTTOM_RIGHT, MenuButtonGeometry.drop(plain, button, 1800, 1100, snap = true).anchor)
        assertEquals(Anchor.BOTTOM_LEFT, MenuButtonGeometry.drop(plain, button, -40, 5000, snap = true).anchor)
        assertEquals(Anchor.TOP_RIGHT, MenuButtonGeometry.drop(plain, button, 1900, 0, snap = true).anchor)
    }

    @Test
    fun withoutSnappingTheButtonStaysWhereItWasDropped() {
        val placement = MenuButtonGeometry.drop(plain, button, 700, 300, snap = false)
        assertEquals(null, placement.anchor)
        assertEquals(Point(700, 300), MenuButtonGeometry.place(plain, button, placement))
        // And comes back to the same spot after being stored.
        val stored = Placement.decode(placement.encode())
        val back = MenuButtonGeometry.place(plain, button, stored)
        assertTrue(kotlin.math.abs(back.x - 700) <= 1 && kotlin.math.abs(back.y - 300) <= 1)
        // A drop outside the allowed area is stored at the nearest allowed spot.
        val outside = MenuButtonGeometry.drop(plain, button, -300, 300, snap = false)
        assertEquals(Point(10, 300), MenuButtonGeometry.place(plain, button, outside))
    }

    @Test
    fun aFreePlacementKeepsItsProportionsOnAnotherScreenShape() {
        val placement = MenuButtonGeometry.drop(plain, button, 950, 575, snap = false)
        val portrait = Screen(1200, 2000, margin = 10)
        assertEquals(Point(550, 975), MenuButtonGeometry.place(portrait, button, placement))
    }

    @Test
    fun aButtonLargerThanTheRoomIsCentred() {
        val tiny = Screen(80, 40, margin = 10)
        assertEquals(Point(-10, -5), MenuButtonGeometry.place(tiny, button, Placement(Anchor.TOP_LEFT)))
        assertEquals(Point(-10, -5), MenuButtonGeometry.clamp(tiny, button, 500, 500))
    }

    @Test
    fun anchorsBelongToTheirEdges() {
        assertEquals(setOf(Edge.TOP), MenuButtonGeometry.edges(plain, button, Placement(Anchor.TOP)))
        assertEquals(setOf(Edge.LEFT, Edge.BOTTOM), MenuButtonGeometry.edges(plain, button, Placement(Anchor.BOTTOM_LEFT)))
        assertEquals(setOf(Edge.RIGHT), MenuButtonGeometry.edges(plain, button, Placement(Anchor.RIGHT)))
        // A free placement belongs to the edge it is closest to.
        assertEquals(setOf(Edge.RIGHT), MenuButtonGeometry.edges(plain, button, Placement(null, 0.9f, 0.5f)))
        assertEquals(setOf(Edge.BOTTOM), MenuButtonGeometry.edges(plain, button, Placement(null, 0.5f, 0.95f)))
    }

    @Test
    fun aSwipeInMustStartAtTheEdgeAndTravelInward() {
        val top = setOf(Edge.TOP)
        assertTrue(MenuButtonGeometry.isSwipeIn(plain, top, 900f, 5f, 910f, 120f, 40, 80))
        // Starts too far from the edge.
        assertFalse(MenuButtonGeometry.isSwipeIn(plain, top, 900f, 200f, 900f, 400f, 40, 80))
        // Too short.
        assertFalse(MenuButtonGeometry.isSwipeIn(plain, top, 900f, 5f, 900f, 50f, 40, 80))
        // Mostly sideways.
        assertFalse(MenuButtonGeometry.isSwipeIn(plain, top, 900f, 5f, 1300f, 100f, 40, 80))
        // The wrong edge.
        assertFalse(MenuButtonGeometry.isSwipeIn(plain, top, 5f, 600f, 200f, 600f, 40, 80))
        assertTrue(MenuButtonGeometry.isSwipeIn(plain, setOf(Edge.LEFT), 5f, 600f, 200f, 600f, 40, 80))
        assertTrue(MenuButtonGeometry.isSwipeIn(plain, setOf(Edge.RIGHT), 1995f, 600f, 1800f, 620f, 40, 80))
        assertTrue(MenuButtonGeometry.isSwipeIn(plain, setOf(Edge.BOTTOM), 500f, 1190f, 500f, 1000f, 40, 80))
        // Outward along the right edge is not a swipe in.
        assertFalse(MenuButtonGeometry.isSwipeIn(plain, setOf(Edge.RIGHT), 1900f, 600f, 1999f, 600f, 200, 80))
        // A corner button answers to both of its edges.
        val corner = setOf(Edge.LEFT, Edge.BOTTOM)
        assertTrue(MenuButtonGeometry.isSwipeIn(plain, corner, 5f, 600f, 200f, 600f, 40, 80))
        assertTrue(MenuButtonGeometry.isSwipeIn(plain, corner, 500f, 1190f, 500f, 1000f, 40, 80))
    }

    @Test
    fun theEdgeZoneStartsWhereTheUsableAreaDoes() {
        val screen = Screen(2000, 1200, Insets(top = 90), margin = 10)
        assertTrue(MenuButtonGeometry.isSwipeIn(screen, setOf(Edge.TOP), 900f, 110f, 900f, 300f, 40, 80))
        assertFalse(MenuButtonGeometry.isSwipeIn(screen, setOf(Edge.TOP), 900f, 140f, 900f, 300f, 40, 80))
    }

    @Test
    fun theMenuOpensTowardTheScreenCentre() {
        val panel = Size(600, 200)
        fun box(anchor: Anchor): Box {
            val at = MenuButtonGeometry.place(plain, button, Placement(anchor))
            return Box(at.x, at.y, button.width, button.height)
        }
        assertEquals(Opens.BELOW, MenuButtonGeometry.opens(plain, box(Anchor.TOP_LEFT), panel, 6))
        assertEquals(Opens.BELOW, MenuButtonGeometry.opens(plain, box(Anchor.TOP), panel, 6))
        assertEquals(Opens.BELOW, MenuButtonGeometry.opens(plain, box(Anchor.TOP_RIGHT), panel, 6))
        assertEquals(Opens.ABOVE, MenuButtonGeometry.opens(plain, box(Anchor.BOTTOM_LEFT), panel, 6))
        assertEquals(Opens.ABOVE, MenuButtonGeometry.opens(plain, box(Anchor.BOTTOM), panel, 6))
        assertEquals(Opens.ABOVE, MenuButtonGeometry.opens(plain, box(Anchor.BOTTOM_RIGHT), panel, 6))
        assertEquals(Opens.RIGHT_OF, MenuButtonGeometry.opens(plain, box(Anchor.LEFT), panel, 6))
        assertEquals(Opens.LEFT_OF, MenuButtonGeometry.opens(plain, box(Anchor.RIGHT), panel, 6))
    }

    @Test
    fun theMenuNeverCoversTheButtonAndStaysOnScreen() {
        val panel = Size(600, 200)
        for (anchor in Anchor.values()) {
            val at = MenuButtonGeometry.place(plain, button, Placement(anchor))
            val box = Box(at.x, at.y, button.width, button.height)
            val menu = MenuButtonGeometry.menuPosition(plain, box, panel, 6)
            assertTrue("$anchor left", menu.x >= 10)
            assertTrue("$anchor top", menu.y >= 10)
            assertTrue("$anchor right", menu.x + panel.width <= 1990)
            assertTrue("$anchor bottom", menu.y + panel.height <= 1190)
            val apart = menu.x >= box.x + box.width || menu.x + panel.width <= box.x ||
                menu.y >= box.y + box.height || menu.y + panel.height <= box.y
            assertTrue("$anchor overlaps", apart)
        }
    }

    @Test
    fun theMenuLinesUpWithTheButtonOnTheSideNearestTheEdge() {
        val panel = Size(600, 200)
        assertEquals(Point(10, 66), MenuButtonGeometry.menuPosition(plain, Box(10, 10, 100, 50), panel, 6))
        assertEquals(Point(700, 66), MenuButtonGeometry.menuPosition(plain, Box(950, 10, 100, 50), panel, 6))
        assertEquals(Point(1390, 66), MenuButtonGeometry.menuPosition(plain, Box(1890, 10, 100, 50), panel, 6))
        assertEquals(Point(1390, 934), MenuButtonGeometry.menuPosition(plain, Box(1890, 1140, 100, 50), panel, 6))
        // Beside a button at the middle of the left edge, centred on it.
        assertEquals(Point(116, 500), MenuButtonGeometry.menuPosition(plain, Box(10, 575, 100, 50), panel, 6))
    }

    @Test
    fun aMenuTooWideToFitBesideTheButtonOpensBelowOrAboveInstead() {
        val wide = Size(1950, 200)
        assertEquals(Opens.BELOW, MenuButtonGeometry.opens(plain, Box(10, 560, 100, 50), wide, 6))
        assertEquals(Opens.ABOVE, MenuButtonGeometry.opens(plain, Box(1890, 590, 100, 50), wide, 6))
        assertEquals(Point(10, 616), MenuButtonGeometry.menuPosition(plain, Box(10, 560, 100, 50), wide, 6))
    }
}
