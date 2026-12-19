package com.supermarsx.uberdisplay.picture

import android.view.MotionEvent

/**
 * What the input path needs to know about the picture: the rectangle it occupies in the view
 * that receives the touches, and which pointers of the current gesture started on it.
 *
 * Positions sent to the PC are relative to [rect], not to the whole view. A pointer that goes
 * down outside the picture is not sent at all; one that started on it is clamped at the edge.
 * While [rect] is null (no picture yet, or a screen without one) the whole view is used.
 */
class PictureInput {
    /** The picture as displayed right now, in the pixels of the touch view. Main thread only. */
    var rect: PictureRect? = null

    /** Bit per pointer id that went down on the picture in the current gesture. */
    private var accepted = 0L

    /** True when a view position is on the picture (always, while there is no rectangle). */
    fun contains(x: Float, y: Float): Boolean = rect?.contains(x, y) ?: true

    fun wireX(value: Float, viewWidth: Int, margin: Float): Int =
        rect?.wireX(value, margin) ?: PictureRect.wire(value, viewWidth, margin)

    fun wireY(value: Float, viewHeight: Int, margin: Float): Int =
        rect?.wireY(value, margin) ?: PictureRect.wire(value, viewHeight, margin)

    /** Call for every finger event before its points are built. */
    fun track(event: MotionEvent) {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                accepted = 0L
                pointerDown(event.getPointerId(0), event.getX(0), event.getY(0))
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                val i = event.actionIndex
                pointerDown(event.getPointerId(i), event.getX(i), event.getY(i))
            }
        }
    }

    /** A pointer went down at a view position: decides once whether it is sent. */
    fun pointerDown(id: Int, x: Float, y: Float): Boolean {
        val inside = contains(x, y)
        if (id in 0..63) {
            accepted = if (inside) accepted or (1L shl id) else accepted and (1L shl id).inv()
        }
        return inside
    }

    /** True for a pointer that started on the picture and is therefore sent. */
    fun accepts(id: Int): Boolean = id !in 0..63 || (accepted and (1L shl id)) != 0L

    /** Takes a pointer out for the rest of the gesture: a contact ruled out as a palm. */
    fun reject(id: Int) {
        if (id in 0..63) accepted = accepted and (1L shl id).inv()
    }

    /** Forgets the gesture. */
    fun reset() {
        accepted = 0L
    }
}
