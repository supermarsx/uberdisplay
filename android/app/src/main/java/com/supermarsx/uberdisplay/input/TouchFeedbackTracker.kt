package com.supermarsx.uberdisplay.input

/**
 * The contacts the touch feedback overlay draws: one slot per pointer that is down, hovering
 * or still fading after its release. No Android types and nothing allocated after
 * construction, so it can be fed from every input event and is unit-tested.
 *
 * Times are milliseconds on any one clock, passed in by the caller. Slots are read by index
 * from 0 until [capacity]; a slot whose [phase] is [PHASE_FREE] holds nothing.
 */
class TouchFeedbackTracker(val capacity: Int = DEFAULT_CAPACITY) {
    private val phases = IntArray(capacity)
    private val ids = IntArray(capacity)
    private val tools = IntArray(capacity)
    private val xs = FloatArray(capacity)
    private val ys = FloatArray(capacity)
    private val startXs = FloatArray(capacity)
    private val startYs = FloatArray(capacity)
    private val pressures = FloatArray(capacity)
    private val buttons = BooleanArray(capacity)
    private val sents = BooleanArray(capacity)
    private val downAts = LongArray(capacity)
    private val releasedAts = LongArray(capacity)

    /**
     * How long a released contact stays in its slot, for the ripple or a short static hold.
     * 0 frees the slot at the release itself.
     */
    var releaseMs: Long = DEFAULT_RELEASE_MS

    fun phase(slot: Int): Int = phases[slot]
    fun pointerId(slot: Int): Int = ids[slot]
    fun tool(slot: Int): Int = tools[slot]
    fun x(slot: Int): Float = xs[slot]
    fun y(slot: Int): Float = ys[slot]

    /** Where the pointer touched the glass, which is what decides whether it is sent. */
    fun startX(slot: Int): Float = startXs[slot]
    fun startY(slot: Int): Float = startYs[slot]

    /** 0 to 1; 0 while hovering. */
    fun pressure(slot: Int): Float = pressures[slot]

    /** True while the pen's side button is held. */
    fun button(slot: Int): Boolean = buttons[slot]

    /** Whether this contact is being sent to the PC, as last reported. */
    fun sent(slot: Int): Boolean = sents[slot]

    /** A pointer touched the glass. Returns its slot, or -1 when every slot is in use. */
    fun down(
        id: Int,
        tool: Int,
        x: Float,
        y: Float,
        pressure: Float,
        button: Boolean,
        sent: Boolean,
        now: Long
    ): Int {
        // A pen that was hovering keeps its slot as it lands.
        var slot = find(id)
        if (slot < 0) slot = claim()
        if (slot < 0) return -1
        phases[slot] = PHASE_DOWN
        ids[slot] = id
        downAts[slot] = now
        startXs[slot] = x
        startYs[slot] = y
        set(slot, tool, x, y, pressure, button, sent)
        return slot
    }

    /**
     * A pointer that is down moved. A move for a pointer that is not tracked (its down was
     * missed or had no free slot) is ignored and returns false.
     */
    fun move(id: Int, tool: Int, x: Float, y: Float, pressure: Float, button: Boolean, sent: Boolean): Boolean {
        val slot = find(id)
        if (slot < 0 || phases[slot] != PHASE_DOWN) return false
        set(slot, tool, x, y, pressure, button, sent)
        return true
    }

    /** A pointer left the glass: it stays where it was for [releaseMs], then its slot is freed. */
    fun up(id: Int, now: Long) {
        val slot = find(id)
        if (slot < 0) return
        if (phases[slot] != PHASE_DOWN) {
            phases[slot] = PHASE_FREE
            return
        }
        release(slot, now)
    }

    /** The gesture was cancelled: every pointer that is down is released at once. */
    fun cancel(now: Long) {
        for (slot in 0 until capacity) {
            if (phases[slot] == PHASE_DOWN) release(slot, now)
        }
    }

    /** The pen is near the glass without touching it. Returns its slot, or -1 when full. */
    fun hover(id: Int, tool: Int, x: Float, y: Float, button: Boolean, sent: Boolean): Int {
        var slot = find(id)
        // A hover report never replaces a pointer that is down.
        if (slot >= 0 && phases[slot] == PHASE_DOWN) return slot
        if (slot < 0) slot = claim()
        if (slot < 0) return -1
        phases[slot] = PHASE_HOVER
        ids[slot] = id
        set(slot, tool, x, y, 0f, button, sent)
        return slot
    }

    /** The pen moved out of range, or landed. Nothing lingers after a hover. */
    fun hoverExit(id: Int) {
        val slot = find(id)
        if (slot >= 0 && phases[slot] == PHASE_HOVER) phases[slot] = PHASE_FREE
    }

    /** Forgets everything, with no fade. */
    fun clear() {
        for (slot in 0 until capacity) phases[slot] = PHASE_FREE
    }

    /**
     * Frees the slots whose release time has passed. Returns true while a released contact is
     * still fading, which is when the caller has to keep drawing frames.
     */
    fun prune(now: Long): Boolean {
        var fading = false
        for (slot in 0 until capacity) {
            if (phases[slot] != PHASE_RELEASED) continue
            if (now - releasedAts[slot] >= releaseMs) phases[slot] = PHASE_FREE else fading = true
        }
        return fading
    }

    /** True when any slot holds something to draw. */
    fun hasAny(): Boolean {
        for (slot in 0 until capacity) if (phases[slot] != PHASE_FREE) return true
        return false
    }

    /** How many pointers are down or hovering. */
    fun activeCount(): Int {
        var count = 0
        for (slot in 0 until capacity) {
            if (phases[slot] == PHASE_DOWN || phases[slot] == PHASE_HOVER) count++
        }
        return count
    }

    /** The slot of the pointer [id] that is down or hovering, or -1. */
    fun slotOf(id: Int): Int = find(id)

    /** How far a released contact is through its fade: 0 at the release, 1 when it is over. */
    fun releaseProgress(slot: Int, now: Long): Float {
        if (phases[slot] != PHASE_RELEASED) return 0f
        if (releaseMs <= 0L) return 1f
        return ((now - releasedAts[slot]).toFloat() / releaseMs).coerceIn(0f, 1f)
    }

    /** Milliseconds since the pointer in [slot] touched the glass. */
    fun sinceDown(slot: Int, now: Long): Long = (now - downAts[slot]).coerceAtLeast(0L)

    private fun set(slot: Int, tool: Int, x: Float, y: Float, pressure: Float, button: Boolean, sent: Boolean) {
        tools[slot] = tool
        xs[slot] = x
        ys[slot] = y
        pressures[slot] = if (pressure < 0f) 0f else if (pressure > 1f) 1f else pressure
        buttons[slot] = button
        sents[slot] = sent
    }

    private fun release(slot: Int, now: Long) {
        if (releaseMs <= 0L) {
            phases[slot] = PHASE_FREE
        } else {
            phases[slot] = PHASE_RELEASED
            releasedAts[slot] = now
        }
    }

    private fun find(id: Int): Int {
        for (slot in 0 until capacity) {
            val phase = phases[slot]
            if ((phase == PHASE_DOWN || phase == PHASE_HOVER) && ids[slot] == id) return slot
        }
        return -1
    }

    /** A free slot, else the one that was released longest ago, else -1. */
    private fun claim(): Int {
        var oldest = -1
        for (slot in 0 until capacity) {
            when (phases[slot]) {
                PHASE_FREE -> return slot
                PHASE_RELEASED -> if (oldest < 0 || releasedAts[slot] < releasedAts[oldest]) oldest = slot
            }
        }
        return oldest
    }

    companion object {
        /** Ten fingers, a pen, and room for a release that is still fading. */
        const val DEFAULT_CAPACITY = 16
        const val DEFAULT_RELEASE_MS = 220L

        const val PHASE_FREE = 0
        const val PHASE_DOWN = 1
        const val PHASE_HOVER = 2
        const val PHASE_RELEASED = 3

        const val TOOL_FINGER = 0
        const val TOOL_STYLUS = 1
        const val TOOL_ERASER = 2

        /** What "is this point sent" is asked about. */
        const val KIND_TOUCH = 0
        const val KIND_PEN = 1
        const val KIND_PEN_HOVER = 2

        /** The kind of input a tool counts as under the Input settings. */
        fun kindOf(tool: Int, hovering: Boolean): Int = when {
            tool == TOOL_FINGER -> KIND_TOUCH
            hovering -> KIND_PEN_HOVER
            else -> KIND_PEN
        }

        /** No animation when the system's animator duration scale is 0 ("remove animations"). */
        fun animationsEnabled(animatorDurationScale: Float): Boolean = animatorDurationScale > 0f
    }
}
