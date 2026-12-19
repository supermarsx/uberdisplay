package com.supermarsx.uberdisplay.input

import android.view.MotionEvent
import com.supermarsx.uberdisplay.protocol.Packet

/**
 * The samples Android batches into one move event. The system delivers touch events once
 * per screen refresh; a digitiser that samples faster (240 Hz and up) has its extra
 * positions stored in the event's history. Forwarding them keeps the digitiser's own rate
 * on the wire, whatever the screen's refresh rate is.
 */
object TouchHistory {
    /**
     * One list of touch points per batched sample of a move [event], oldest first; the
     * event's current position is not included. Empty for anything but a move.
     */
    fun batches(
        event: MotionEvent,
        width: Int,
        height: Int,
        withSize: Boolean,
        picture: com.supermarsx.uberdisplay.picture.PictureInput? = null
    ): List<List<Packet.TouchPoint>> {
        if (event.actionMasked != MotionEvent.ACTION_MOVE) return emptyList()
        val history = event.historySize
        if (history == 0) return emptyList()
        val pointers = event.pointerCount
        val out = ArrayList<List<Packet.TouchPoint>>(history)
        for (h in 0 until history) {
            val points = ArrayList<Packet.TouchPoint>(pointers)
            for (i in 0 until pointers) {
                // Only fingers that went down on the picture, placed relative to it.
                if (picture != null && !picture.accepts(event.getPointerId(i))) continue
                points.add(
                    Packet.TouchPoint(
                        pointerId = event.getPointerId(i),
                        down = true,
                        x = picture?.wireX(event.getHistoricalX(i, h), width, 0f)
                            ?: PenMath.normalize(event.getHistoricalX(i, h), width, 0f),
                        y = picture?.wireY(event.getHistoricalY(i, h), height, 0f)
                            ?: PenMath.normalize(event.getHistoricalY(i, h), height, 0f),
                        size = if (withSize) {
                            (event.getHistoricalSize(i, h).coerceIn(0f, 1f) * PenMath.WIRE_MAX).toInt()
                        } else {
                            0
                        }
                    )
                )
            }
            out.add(points)
        }
        return out
    }
}
