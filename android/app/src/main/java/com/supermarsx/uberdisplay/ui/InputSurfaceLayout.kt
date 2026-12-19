package com.supermarsx.uberdisplay.ui

import android.content.Context
import android.util.AttributeSet
import android.view.MotionEvent
import android.widget.FrameLayout
import com.supermarsx.uberdisplay.input.PointerRouter

/**
 * The second-screen surface. Touch, stylus and hover events that no control on top of it
 * consumed end up here and are forwarded to the host. Handling them in onTouchEvent (rather
 * than a listener) lets the SonarPen SDK rewrite events before we see them.
 */
class InputSurfaceLayout @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : FrameLayout(context, attrs) {
    var router: PointerRouter? = null

    /** The touch feedback overlay, which only watches the events handled here. */
    var feedback: TouchFeedbackView? = null

    /** "Local zoom": takes two-finger gestures for the picture before they reach the router. */
    var pictureGestures: PictureGestures? = null

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        // Swipes from the side edges are for the PC and the gestures, not Android's back gesture.
        if (changed) com.supermarsx.uberdisplay.input.gestures.SystemGestures.exclude(this)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val router = router ?: return super.onTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            // Deliver stylus samples as they arrive instead of once per frame.
            requestUnbufferedDispatch(event)
        }
        val handled = pictureGestures?.handle(event) { router.onTouch(this, it) } ?: router.onTouch(this, event)
        // After forwarding, so the marks cost the PC nothing and know what was sent.
        feedback?.observe(event)
        return handled
    }

    override fun onHoverEvent(event: MotionEvent): Boolean {
        val router = router ?: return super.onHoverEvent(event)
        val handled = router.onHover(this, event)
        feedback?.observe(event)
        return handled || super.onHoverEvent(event)
    }
}
