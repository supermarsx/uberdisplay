package com.supermarsx.uberdisplay.input

import java.util.concurrent.atomic.AtomicLong

/**
 * Counts of what was sent to the host and what kinds of pointer were seen, since the app
 * started. Read by the diagnostics screen; holds no Android types.
 */
object InputStats {
    val touchPackets = AtomicLong()
    val penPackets = AtomicLong()
    val keyPackets = AtomicLong()
    val sonarPenButtonPresses = AtomicLong()

    /** True while the SonarPen SDK is running on a session screen. */
    @Volatile
    var sonarPenRunning: Boolean = false

    /** The last state the SonarPen SDK reported, or null when it never reported one. */
    @Volatile
    var sonarPenLastState: Int? = null

    @Volatile
    private var toolMask = 0

    /** Records a `MotionEvent.TOOL_TYPE_*` value seen on a session screen. */
    fun sawTool(toolType: Int) {
        if (toolType !in 0..30) return
        val bit = 1 shl toolType
        if (toolMask and bit == 0) {
            synchronized(this) { toolMask = toolMask or bit }
        }
    }

    /** Names of the pointer kinds seen so far, in a fixed order. */
    fun toolsSeen(): List<String> {
        val mask = toolMask
        return (0..30).filter { mask and (1 shl it) != 0 }.map(::toolName)
    }

    /** `MotionEvent.TOOL_TYPE_*` as a word; the values are spelled out to stay off Android types. */
    fun toolName(toolType: Int): String = when (toolType) {
        0 -> "unknown"
        1 -> "finger"
        2 -> "stylus"
        3 -> "mouse"
        4 -> "eraser"
        else -> "type $toolType"
    }

    fun reset() {
        touchPackets.set(0)
        penPackets.set(0)
        keyPackets.set(0)
        sonarPenButtonPresses.set(0)
        sonarPenLastState = null
        synchronized(this) { toolMask = 0 }
    }
}
