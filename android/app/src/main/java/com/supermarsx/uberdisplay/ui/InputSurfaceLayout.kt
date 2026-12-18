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

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val router = router ?: return super.onTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            // Deliver stylus samples as they arrive instead of once per frame.
            requestUnbufferedDispatch(event)
        }
        return router.onTouch(this, event)
    }

    override fun onHoverEvent(event: MotionEvent): Boolean {
        val router = router ?: return super.onHoverEvent(event)
        return router.onHover(this, event) || super.onHoverEvent(event)
    }
}
