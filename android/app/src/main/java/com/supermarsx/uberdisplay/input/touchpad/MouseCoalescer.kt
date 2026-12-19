package com.supermarsx.uberdisplay.input.touchpad

import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import kotlin.math.abs

/**
 * Collects pointer motion and wheel movement between frames and turns it into at most one
 * `MouseEvent` per frame. Whatever does not fit a packet stays for the next one: the part
 * below one count, and anything beyond what an `i16` holds. A button change is not held
 * back: [setButtons] returns its packet at once, carrying the motion collected so far so the
 * PC sees movement and click in the order they happened.
 */
class MouseCoalescer(
    /** Shortest time between two motion packets: 120 per second at most. */
    private val minIntervalNanos: Long = 8_200_000L
) {
    private var x = 0f
    private var y = 0f
    private var v = 0f
    private var h = 0f
    private var buttons = 0

    /** Whether everything on the wheel since the last packet came from a touchpad gesture. */
    private var precise = true
    private var lastFrameAt = NEVER

    /** True while a whole count of motion or wheel is waiting. */
    val pending: Boolean
        get() = abs(x) >= 1f || abs(y) >= 1f || abs(v) >= 1f || abs(h) >= 1f

    fun addMotion(dx: Float, dy: Float) {
        x += dx
        y += dy
    }

    fun addScroll(dv: Float, dh: Float, precise: Boolean) {
        val idle = abs(v) < 1f && abs(h) < 1f
        this.precise = if (idle) precise else this.precise && precise
        v += dv
        h += dh
    }

    /** The packet announcing a new button state, or null when [mask] is what the PC has. */
    fun setButtons(mask: Int): Packet.MouseEvent? {
        if (mask == buttons) return null
        buttons = mask
        return take()
    }

    /**
     * Once per display frame: the packet for what has been collected, or null when there is
     * nothing whole to send or the last packet is too recent. [nowNanos] is the frame time.
     */
    fun frame(nowNanos: Long): Packet.MouseEvent? {
        if (!pending) return null
        if (lastFrameAt != NEVER && nowNanos - lastFrameAt < minIntervalNanos) return null
        lastFrameAt = nowNanos
        return take()
    }

    /** What is waiting, now, whatever the time; null when there is nothing whole. */
    fun flush(): Packet.MouseEvent? = if (pending) take() else null

    /** Forgets motion and wheel that were never sent. The button state stays. */
    fun clear() {
        x = 0f
        y = 0f
        v = 0f
        h = 0f
    }

    /** Forgets everything, the button state included. */
    fun reset() {
        clear()
        buttons = 0
        lastFrameAt = NEVER
    }

    private fun take(): Packet.MouseEvent {
        val dx = whole(x)
        val dy = whole(y)
        val wheelV = whole(v)
        val wheelH = whole(h)
        x -= dx
        y -= dy
        v -= wheelV
        h -= wheelH
        val wheel = wheelV != 0 || wheelH != 0
        return Packet.MouseEvent(
            buttons = buttons,
            dx = dx,
            dy = dy,
            wheelV = wheelV,
            wheelH = wheelH,
            flags = if (wheel && precise) DeviceProtocol.MOUSE_FLAG_PRECISE else 0
        )
    }

    /** The whole counts in [value] that fit an `i16`, rounded towards zero. */
    private fun whole(value: Float): Int = value.toInt().coerceIn(-LIMIT, LIMIT)

    private companion object {
        const val LIMIT = 32767
        const val NEVER = Long.MIN_VALUE
    }
}
