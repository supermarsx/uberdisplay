package com.supermarsx.uberdisplay.screentest

/**
 * What the touch tests count: how many contacts were down at once, and how many position
 * samples per second the touch panel delivers while a finger moves. Plain arithmetic, no
 * Android; times are event times in milliseconds.
 */
class TouchStats(
    private val windowMs: Long = 500L,
    private val pauseMs: Long = 60L,
    private val minSamples: Int = 12
) {
    private val times = ArrayDeque<Long>()

    /** Contacts down right now. */
    var contacts = 0
        private set

    /** The most contacts seen down at the same time. */
    var maxContacts = 0
        private set

    /** Position samples counted, batched ("historical") ones included. */
    var samples = 0L
        private set

    /** The latest steady estimate of samples per second; 0 until there is one. */
    var sampleHz = 0.0
        private set

    /** The highest steady estimate so far; 0 until there is one. */
    var peakHz = 0.0
        private set

    /** [count] contacts are down now. */
    fun contacts(count: Int) {
        contacts = count.coerceAtLeast(0)
        if (contacts > maxContacts) maxContacts = contacts
    }

    /**
     * One position sample of the first contact, taken at [timeMs]. Every sample of a move
     * counts, the batched ones as well as the newest. A gap longer than a pause (the finger
     * stopped, or lifted) starts the estimate over, so standing still does not lower it.
     */
    fun sample(timeMs: Long) {
        samples++
        val last = times.lastOrNull()
        if (last != null && (timeMs < last || timeMs - last > pauseMs)) times.clear()
        times.addLast(timeMs)
        while (times.size > 1 && timeMs - times.first() > windowMs) times.removeFirst()
        val span = timeMs - times.first()
        // Event times are whole milliseconds; a short span would make the estimate coarse.
        if (times.size >= minSamples && span >= windowMs / 4) {
            sampleHz = (times.size - 1) * 1000.0 / span
            if (sampleHz > peakHz) peakHz = sampleHz
        }
    }

    /** The contact that was being sampled lifted: the next one starts a new estimate. */
    fun gestureEnded() {
        times.clear()
    }

    fun reset() {
        times.clear()
        contacts = 0
        maxContacts = 0
        samples = 0
        sampleHz = 0.0
        peakHz = 0.0
    }
}

/**
 * The trace grid: the screen cut into cells that are marked once a touch sample lands in
 * them. Cells that stay unmarked after the whole screen was traced are dead zones.
 */
class TraceGrid(val width: Int, val height: Int, cell: Int) {
    val cell: Int = cell.coerceAtLeast(1)
    val columns: Int = if (width <= 0) 0 else (width + this.cell - 1) / this.cell
    val rows: Int = if (height <= 0) 0 else (height + this.cell - 1) / this.cell
    private val marked = BooleanArray(columns * rows)

    val total: Int get() = marked.size

    var touched = 0
        private set

    /** Marks the cell under ([x], [y]). True when that cell was not marked before. */
    fun mark(x: Float, y: Float): Boolean {
        if (total == 0 || x.isNaN() || y.isNaN() || x < 0 || y < 0) return false
        // A sample on the very edge of the panel can report the size itself.
        val column = (x.toInt() / cell).coerceIn(0, columns - 1)
        val row = (y.toInt() / cell).coerceIn(0, rows - 1)
        val index = row * columns + column
        if (marked[index]) return false
        marked[index] = true
        touched++
        return true
    }

    fun isMarked(column: Int, row: Int): Boolean =
        column in 0 until columns && row in 0 until rows && marked[row * columns + column]

    /** The share of cells touched, 0..1. */
    val fraction: Float get() = if (total == 0) 0f else touched.toFloat() / total

    fun clear() {
        marked.fill(false)
        touched = 0
    }
}

/** Touches that start at the edge of the screen, where the system keeps gestures of its own. */
object EdgeZones {
    enum class Edge { LEFT, TOP, RIGHT, BOTTOM }

    /**
     * The edge a touch at ([x], [y]) starts on, on a [width] x [height] screen with an edge
     * band [band] pixels deep; null away from the edges. In a corner the nearer edge wins.
     */
    fun edgeAt(x: Float, y: Float, width: Int, height: Int, band: Int): Edge? {
        if (width <= 0 || height <= 0 || band <= 0) return null
        val distances = listOf(
            Edge.LEFT to x,
            Edge.TOP to y,
            Edge.RIGHT to width - 1 - x,
            Edge.BOTTOM to height - 1 - y
        )
        val nearest = distances.minByOrNull { it.second } ?: return null
        return if (nearest.second < band) nearest.first else null
    }

    /** Per edge: touches that started there, and how many of them the system took over. */
    class Counts {
        private val started = IntArray(Edge.values().size)
        private val taken = IntArray(Edge.values().size)

        fun started(edge: Edge) {
            started[edge.ordinal]++
        }

        /** The app was told the touch is no longer its own (the system claimed the gesture). */
        fun taken(edge: Edge) {
            taken[edge.ordinal]++
        }

        fun startedAt(edge: Edge): Int = started[edge.ordinal]

        fun takenAt(edge: Edge): Int = taken[edge.ordinal]

        fun clear() {
            started.fill(0)
            taken.fill(0)
        }
    }
}
