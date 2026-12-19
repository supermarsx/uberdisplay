package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.MacroGrid
import com.supermarsx.uberdisplay.input.MacroGrid.Config
import com.supermarsx.uberdisplay.input.MacroGrid.Item
import com.supermarsx.uberdisplay.input.MacroGrid.Overflow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Where the macro pad's tiles go: columns, spans, groups, pages and what does not fit. */
class MacroGridTest {
    private fun items(count: Int) = List(count) { Item(it) }

    /** 4 columns and 3 rows of 100 x 100 cells with a gap of 10. */
    private val fixed = Config(width = 430f, height = 320f, columns = 4, rows = 3, gap = 10f)

    @Test
    fun columnsComeFromTheTileSizeUnlessSet() {
        assertEquals(4, MacroGrid.columns(430f, 0, 100f, 10f))
        assertEquals(3, MacroGrid.columns(429f, 0, 100f, 10f))
        assertEquals(1, MacroGrid.columns(50f, 0, 100f, 10f))
        assertEquals(6, MacroGrid.columns(430f, 6, 100f, 10f))
        assertEquals(MacroGrid.MAX_COLUMNS, MacroGrid.columns(430f, 99, 100f, 10f))
        val auto = MacroGrid.layout(items(1), Config(width = 430f, height = 500f, tile = 100f, gap = 10f, aspect = 0.5f))
        assertEquals(4, auto.columns)
        assertEquals(100f, auto.cellWidth, 0.01f)
        assertEquals(50f, auto.cellHeight, 0.01f)
        // (500 + 10) / (50 + 10) = 8.5 rows.
        assertEquals(8, auto.rows)
    }

    @Test
    fun tilesFillRowsLeftToRight() {
        val result = MacroGrid.layout(items(6), fixed)
        assertEquals(4, result.columns)
        assertEquals(3, result.rows)
        assertEquals(100f, result.cellWidth, 0.01f)
        assertEquals(100f, result.cellHeight, 0.01f)
        val cells = result.screens.single().cells
        assertEquals(listOf(0, 1, 2, 3, 4, 5), cells.map { it.index })
        assertEquals(MacroGrid.Rect(0f, 0f, 100f, 100f), cells[0].rect)
        assertEquals(MacroGrid.Rect(330f, 0f, 430f, 100f), cells[3].rect)
        assertEquals(MacroGrid.Rect(0f, 110f, 100f, 210f), cells[4].rect)
    }

    @Test
    fun aTileCanSpanSeveralCells() {
        val list = listOf(Item(0, w = 2, h = 2), Item(1), Item(2), Item(3), Item(4, w = 2), Item(5))
        val cells = MacroGrid.layout(list, fixed).screens.single().cells
        assertEquals(MacroGrid.Rect(0f, 0f, 210f, 210f), cells[0].rect)
        assertEquals(MacroGrid.Rect(220f, 0f, 320f, 100f), cells[1].rect)
        assertEquals(MacroGrid.Rect(330f, 0f, 430f, 100f), cells[2].rect)
        // The second row starts beside the tall tile.
        assertEquals(MacroGrid.Rect(220f, 110f, 320f, 210f), cells[3].rect)
        // Two cells wide does not fit the one cell left in that row.
        assertEquals(MacroGrid.Rect(0f, 220f, 210f, 320f), cells[4].rect)
        assertEquals(MacroGrid.Rect(220f, 220f, 320f, 320f), cells[5].rect)
        // No two tiles overlap.
        for (a in cells) for (b in cells) {
            if (a === b) continue
            val apart = a.rect.right <= b.rect.left || b.rect.right <= a.rect.left ||
                a.rect.bottom <= b.rect.top || b.rect.bottom <= a.rect.top
            assertTrue("${a.index} over ${b.index}", apart)
        }
    }

    @Test
    fun aSpanWiderOrTallerThanTheGridIsCutToIt() {
        val cells = MacroGrid.layout(listOf(Item(0, w = 9, h = 1), Item(1, w = 0, h = -2)), fixed).screens.single().cells
        assertEquals(4, cells[0].w)
        assertEquals(MacroGrid.Rect(0f, 0f, 430f, 100f), cells[0].rect)
        assertEquals(1, cells[1].w)
        assertEquals(1, cells[1].h)
        // Paged: never taller than a screen.
        val tall = MacroGrid.layout(listOf(Item(0, h = 8)), fixed.copy(overflow = Overflow.PAGED))
        assertEquals(3, tall.screens.single().cells.single().h)
        assertEquals(320f, tall.screens.single().cells.single().rect.bottom, 0.01f)
    }

    @Test
    fun whatDoesNotFitScrollsOrGoesToAFurtherScreen() {
        val scroll = MacroGrid.layout(items(20), fixed)
        assertEquals(1, scroll.screens.size)
        assertEquals(20, scroll.screens[0].cells.size)
        // Five rows of 100 with four gaps of 10.
        assertEquals(540f, scroll.screens[0].contentHeight, 0.01f)

        val paged = MacroGrid.layout(items(20), fixed.copy(overflow = Overflow.PAGED))
        assertEquals(listOf(12, 8), paged.screens.map { it.cells.size })
        assertEquals(listOf(0, 0), paged.screens.map { it.page })
        assertEquals(320f, paged.screens[0].contentHeight, 0.01f)
        assertEquals(12, paged.screens[1].cells.first().index)
        assertEquals(0f, paged.screens[1].cells.first().rect.top, 0.01f)
        // Nothing is ever drawn below the screen.
        for (screen in paged.screens) for (cell in screen.cells) assertTrue(cell.rect.bottom <= 320.5f)
    }

    @Test
    fun aTallTileIsNotCutByAScreenBreak() {
        // Rows 0..1 full, then a tile two rows tall: it cannot start on row 2 of 3.
        val list = items(8) + Item(8, h = 2) + Item(9)
        val paged = MacroGrid.layout(list, fixed.copy(overflow = Overflow.PAGED))
        assertEquals(2, paged.screens.size)
        assertEquals(listOf(0, 1, 2, 3, 4, 5, 6, 7), paged.screens[0].cells.map { it.index })
        val tall = paged.screens[1].cells.first { it.index == 8 }
        assertEquals(MacroGrid.Rect(0f, 0f, 100f, 210f), tall.rect)
    }

    @Test
    fun pagesAreInOrderOfFirstUseAndEachHasItsOwnScreens() {
        val list = listOf(
            Item(0, page = "Main"), Item(1, page = "Media"), Item(2, page = "Main"), Item(3, page = "Media"),
            Item(4, page = "Work")
        )
        val result = MacroGrid.layout(list, fixed)
        assertEquals(listOf("Main", "Media", "Work"), result.pages)
        assertEquals(listOf("Main", "Media", "Work"), result.screens.map { it.title })
        assertEquals(listOf(listOf(0, 2), listOf(1, 3), listOf(4)), result.screens.map { s -> s.cells.map { it.index } })
        assertEquals(1, result.screenOfPage("Media"))
        assertEquals(-1, result.screenOfPage("Nowhere"))

        // A long page takes several screens when paged; the next page starts after them.
        val long = List(14) { Item(it, page = "Main") } + Item(14, page = "Media")
        val paged = MacroGrid.layout(long, fixed.copy(overflow = Overflow.PAGED))
        assertEquals(listOf(0, 0, 1), paged.screens.map { it.page })
        assertEquals(2, paged.screenOfPage("Media"))
    }

    @Test
    fun aGroupStartsOnANewRowUnderItsHeading() {
        val list = listOf(
            Item(0), Item(1), Item(2, group = "Sound"), Item(3, group = "Sound"), Item(4, group = "Video")
        )
        val screen = MacroGrid.layout(list, fixed.copy(header = 20f)).screens.single()
        assertEquals(listOf("Sound", "Video"), screen.headings.map { it.title })
        // Row of ungrouped tiles, gap, heading, gap, row, gap, heading, gap, row.
        assertEquals(MacroGrid.Rect(0f, 110f, 430f, 130f), screen.headings[0].rect)
        assertEquals(140f, screen.cells[2].rect.top, 0.01f)
        assertEquals(0f, screen.cells[2].rect.left, 0.01f)
        assertEquals(250f, screen.headings[1].rect.top, 0.01f)
        assertEquals(280f, screen.cells[4].rect.top, 0.01f)
        assertEquals(380f, screen.contentHeight, 0.01f)

        // Paged: a heading is never left alone at the foot of a screen.
        val paged = MacroGrid.layout(
            items(8) + Item(8, group = "Sound"), fixed.copy(header = 20f, overflow = Overflow.PAGED)
        )
        assertEquals(2, paged.screens.size)
        assertEquals(0, paged.screens[0].headings.size)
        assertEquals(0f, paged.screens[1].headings.single().rect.top, 0.01f)
        assertEquals(30f, paged.screens[1].cells.single().rect.top, 0.01f)
    }

    @Test
    fun anEmptyPadStillHasOneScreen() {
        val result = MacroGrid.layout(emptyList(), fixed)
        assertEquals(1, result.screens.size)
        assertEquals(listOf(""), result.pages)
        assertTrue(result.screens[0].cells.isEmpty())
        // Nonsense sizes do not crash.
        val odd = MacroGrid.layout(items(3), Config(width = 0f, height = -5f, tile = 0f, gap = -3f))
        assertEquals(3, odd.screens.sumOf { it.cells.size })
    }
}
