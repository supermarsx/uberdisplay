package com.supermarsx.uberdisplay.ui

import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.LinearLayout
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.TouchpadLink
import com.supermarsx.uberdisplay.input.touchpad.TouchpadView

/**
 * The touchpad as a panel over the Second screen, the way the keyboard overlay works there:
 * switched on from the session menu, with its own saved size and position
 * (`touchpad_overlay`). The panel's view takes the touches that start on it, so they move the
 * PC's pointer and are not also forwarded as touches; a touch beside the panel goes to the
 * picture as usual.
 *
 * Adds its own two buttons to the session menu, after [menuAfter].
 */
class TouchpadOverlay(
    root: FrameLayout,
    /** The view the panel is stacked directly above. */
    above: View,
    menuAfter: View,
    topInset: () -> Int,
    /** Called before the layout editor opens, to fold the session menu away. */
    private val beforeEdit: () -> Unit
) {
    private val context = root.context
    private val pad = TouchpadView(context).apply {
        visibility = View.GONE
        passThrough = true
        usesOutside = false
    }
    private val frame: TouchpadFrame
    private val editButton: MaterialButton

    val isShown: Boolean get() = pad.visibility == View.VISIBLE

    /** Gestures on the pad set to show the keyboard, open the session menu or switch touch or pen input. */
    var onLocalAction: ((com.supermarsx.uberdisplay.input.gestures.GestureAction) -> Unit)?
        get() = pad.onLocalAction
        set(value) {
            pad.onLocalAction = value
        }
    val isEditing: Boolean get() = frame.isEditing

    init {
        root.addView(
            pad, root.indexOfChild(above) + 1,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
        frame = TouchpadFrame(root, pad, PadFrameKeys.OVERLAY, TouchpadFrame.OVERLAY_DEFAULT, topInset)

        val menu = menuAfter.parent as ViewGroup
        val gap = (8 * context.resources.displayMetrics.density).toInt()
        fun button(text: Int): MaterialButton = MaterialButton(
            context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
        ).apply { setText(text) }
        fun params() = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
        ).apply { marginStart = gap }

        val toggle = button(R.string.tp_overlay_toggle)
        toggle.setOnClickListener { toggle() }
        editButton = button(R.string.tp_overlay_edit)
        editButton.visibility = View.GONE
        editButton.setOnClickListener {
            if (!frame.isEditing) beforeEdit()
            frame.toggleEditor()
        }
        val at = menu.indexOfChild(menuAfter) + 1
        menu.addView(toggle, at, params())
        menu.addView(editButton, at + 1, params())
    }

    /** Shows or hides the panel. */
    fun toggle() {
        val show = !isShown
        if (show) {
            pad.applyPrefs()
            // Placed before it is shown, so it never covers more of the picture than it should.
            frame.apply()
            renderNotice()
        } else {
            frame.hideEditor()
            pad.release()
        }
        pad.visibility = if (show) View.VISIBLE else View.GONE
        editButton.visibility = pad.visibility
    }

    fun hideEditor() = frame.hideEditor()

    /** Reads the Touchpad settings again; call on resume and when a profile arrives. */
    fun applyPrefs() {
        pad.applyPrefs()
        if (isShown) {
            frame.apply()
            renderNotice()
        }
    }

    /** Lets go of every button held on the PC; call when the screen stops or pauses. */
    fun release() = pad.release()

    /** A PC that has said what it supports and left the touchpad out. */
    private fun renderNotice() {
        pad.notice = if (TouchpadLink.known() && !TouchpadLink.supported()) {
            context.getString(R.string.touchpad_unsupported)
        } else {
            null
        }
    }
}
