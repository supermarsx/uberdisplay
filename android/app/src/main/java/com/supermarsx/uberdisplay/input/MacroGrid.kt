package com.supermarsx.uberdisplay.input

import kotlin.math.floor

/**
 * Where the tiles of the macro pad go. Lengths are plain numbers in one unit of the
 * caller's choosing (the view passes pixels); nothing here uses Android types.
 *
 * The pad is a grid of equal cells. A tile takes `w` x `h` cells and tiles are placed in
 * order, left to right and top to bottom, each in the first place after the one before it
 * where it fits. A group starts on a new row under its heading. Every page of the pad is
 * laid out by itself; what does not fit the height either scrolls ([Overflow.SCROLL]) or
 * continues on a further screen of the same page ([Overflow.PAGED]).
 */
object MacroGrid {
    enum class Overflow { SCROLL, PAGED }

    data class Config(
        val width: Float,
        val height: Float,
        /** Cells across; 0 fits as many tiles of [tile] width as the width holds. */
        val columns: Int = 0,
        /** Cells down one screen; 0 follows from the cell width and [aspect]. */
        val rows: Int = 0,
        /** The tile width aimed at while [columns] is 0. */
        val tile: Float = 152f,
        val gap: Float = 8f,
        /** The height of a group heading. */
        val header: Float = 28f,
        /** Cell height over cell width while [rows] is 0. */
        val aspect: Float = 0.72f,
        val overflow: Overflow = Overflow.SCROLL
    )

    /** One button to place: its place in the pad's list, its span, its page and group. */
    data class Item(val index: Int, val w: Int = 1, val h: Int = 1, val page: String = "", val group: String = "")

    data class Rect(val left: Float, val top: Float, val right: Float, val bottom: Float) {
        val width: Float get() = right - left
        val height: Float get() = bottom - top

        fun contains(x: Float, y: Float): Boolean = x >= left && x < right && y >= top && y < bottom
    }

    data class Cell(val index: Int, val rect: Rect, val column: Int, val w: Int, val h: Int)

    data class Heading(val title: String, val rect: Rect)

    /** One screenful. [contentHeight] is more than the height only when the screen scrolls. */
    data class Screen(
        val page: Int,
        val title: String,
        val cells: List<Cell>,
        val headings: List<Heading>,
        val contentHeight: Float,
        /** The cells of the rows in use that no tile covers. */
        val empty: List<Rect> = emptyList()
    )

    data class Result(
        val columns: Int,
        /** Whole rows one screen shows. */
        val rows: Int,
        val cellWidth: Float,
        val cellHeight: Float,
        /** The pages' names, in order. */
        val pages: List<String>,
        /** Never empty: an empty pad has one empty screen. */
        val screens: List<Screen>
    ) {
        /** The first screen of the page called [name], or -1. */
        fun screenOfPage(name: String): Int {
            val page = pages.indexOf(name)
            return if (page < 0) -1 else screens.indexOfFirst { it.page == page }
        }
    }

    /** How many cells go across: [columns] when set, else as many [tile]-wide ones as fit. */
    fun columns(width: Float, columns: Int, tile: Float, gap: Float): Int {
        if (columns > 0) return columns.coerceAtMost(MAX_COLUMNS)
        val wanted = tile.coerceAtLeast(1f)
        return floor((width + gap) / (wanted + gap)).toInt().coerceIn(1, MAX_COLUMNS)
    }

    fun layout(items: List<Item>, config: Config): Result {
        val gap = config.gap.coerceAtLeast(0f)
        val width = config.width.coerceAtLeast(1f)
        val height = config.height.coerceAtLeast(1f)
        val columns = columns(width, config.columns, config.tile, gap)
        val cellWidth = ((width - gap * (columns - 1)) / columns).coerceAtLeast(1f)
        val rows: Int
        val cellHeight: Float
        if (config.rows > 0) {
            rows = config.rows.coerceAtMost(MAX_ROWS)
            cellHeight = ((height - gap * (rows - 1)) / rows).coerceAtLeast(1f)
        } else {
            cellHeight = (cellWidth * config.aspect).coerceAtLeast(1f)
            rows = floor((height + gap) / (cellHeight + gap)).toInt().coerceAtLeast(1)
        }
        val paged = config.overflow == Overflow.PAGED

        val pages = items.map { it.page }.distinct()
        val screens = ArrayList<Screen>()
        for ((pageIndex, page) in pages.withIndex()) {
            val blocks = ArrayList<Block>()
            // A run of buttons with the same group is one section; the heading belongs to a
            // named group only.
            var section = ArrayList<Item>()
            var group: String? = null
            fun close() {
                if (section.isNotEmpty()) blocks.addAll(blocksOf(section, group.orEmpty(), columns, if (paged) rows else MAX_SPAN))
                section = ArrayList()
            }
            for (item in items) {
                if (item.page != page) continue
                if (group != null && item.group != group) close()
                group = item.group
                section.add(item)
            }
            close()

            // Stack the blocks; in paged mode a block that does not fit starts a new screen.
            var cells = ArrayList<Cell>()
            var headings = ArrayList<Heading>()
            var empty = ArrayList<Rect>()
            var y = 0f
            fun flush(contentHeight: Float) {
                screens.add(Screen(pageIndex, page, cells, headings, contentHeight, empty))
                cells = ArrayList()
                headings = ArrayList()
                empty = ArrayList()
                y = 0f
            }
            for (block in blocks) {
                val headerHeight = if (block.heading != null) config.header + gap else 0f
                val blockHeight = headerHeight + block.rows * cellHeight + (block.rows - 1) * gap
                if (paged && y > 0f && y + blockHeight > height + EPSILON) flush(height)
                if (block.heading != null) {
                    headings.add(Heading(block.heading, Rect(0f, y, width, y + config.header)))
                }
                val top = y + headerHeight
                for (placed in block.items) {
                    val left = placed.column * (cellWidth + gap)
                    val itemTop = top + placed.row * (cellHeight + gap)
                    cells.add(
                        Cell(
                            placed.item.index,
                            Rect(
                                left, itemTop,
                                left + placed.w * cellWidth + (placed.w - 1) * gap,
                                itemTop + placed.h * cellHeight + (placed.h - 1) * gap
                            ),
                            placed.column, placed.w, placed.h
                        )
                    )
                }
                for ((holeRow, holeColumn) in block.holes) {
                    val left = holeColumn * (cellWidth + gap)
                    val holeTop = top + holeRow * (cellHeight + gap)
                    empty.add(Rect(left, holeTop, left + cellWidth, holeTop + cellHeight))
                }
                y += blockHeight + gap
            }
            flush(if (paged) height else maxOf(height, y - gap))
        }
        if (screens.isEmpty()) screens.add(Screen(0, "", emptyList(), emptyList(), height))
        return Result(columns, rows, cellWidth, cellHeight, if (pages.isEmpty()) listOf("") else pages, screens)
    }

    private class Placed(val item: Item, val row: Int, val column: Int, val w: Int, val h: Int)

    /** Rows that must stay together (a tile spans them), with the section's heading on the first. */
    private class Block(
        val heading: String?,
        val rows: Int,
        val items: List<Placed>,
        /** Row and column of every cell of the block no tile covers. */
        val holes: List<Pair<Int, Int>>
    )

    /**
     * Places one section in a grid of [columns] and cuts it into the smallest runs of rows no
     * tile crosses. A span wider than the grid is cut to the grid; one taller than [maxRows]
     * to that.
     */
    private fun blocksOf(section: List<Item>, heading: String, columns: Int, maxRows: Int): List<Block> {
        val taken = ArrayList<BooleanArray>()
        fun free(row: Int, column: Int, w: Int, h: Int): Boolean {
            for (r in row until row + h) {
                val line = taken.getOrNull(r) ?: continue
                for (c in column until column + w) if (line[c]) return false
            }
            return true
        }
        val placed = ArrayList<Placed>()
        var row = 0
        var column = 0
        for (item in section) {
            val w = item.w.coerceIn(1, columns)
            val h = item.h.coerceIn(1, maxRows.coerceAtLeast(1))
            while (column + w > columns || !free(row, column, w, h)) {
                column += 1
                if (column + w > columns) {
                    column = 0
                    row += 1
                }
            }
            while (taken.size < row + h) taken.add(BooleanArray(columns))
            for (r in row until row + h) for (c in column until column + w) taken[r][c] = true
            placed.add(Placed(item, row, column, w, h))
            column += w
        }
        // A cut is allowed below a row when no tile reaches from it into the next.
        val total = taken.size
        val crossed = BooleanArray(total)
        for (p in placed) for (r in p.row until p.row + p.h - 1) crossed[r] = true
        val blocks = ArrayList<Block>()
        var start = 0
        for (r in 0 until total) {
            if (crossed[r] && r < total - 1) continue
            val from = start
            blocks.add(
                Block(
                    if (from == 0 && heading.isNotEmpty()) heading else null,
                    r - from + 1,
                    placed.filter { it.row in from..r }.map { Placed(it.item, it.row - from, it.column, it.w, it.h) },
                    (from..r).flatMap { line -> (0 until columns).filter { !taken[line][it] }.map { (line - from) to it } }
                )
            )
            start = r + 1
        }
        return blocks
    }

    const val MAX_COLUMNS = 24
    const val MAX_ROWS = 24
    const val MAX_SPAN = MacroPadFormat.MAX_SPAN
    private const val EPSILON = 0.5f
}
