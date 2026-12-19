package com.supermarsx.uberdisplay.ui

import android.app.Activity
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.Toast
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.MacroFrame
import com.supermarsx.uberdisplay.input.MacroLocal
import com.supermarsx.uberdisplay.input.MacroPadView
import com.supermarsx.uberdisplay.input.MacroRepository

/**
 * The macro pad as a panel over the Second screen, offered the way the touchpad panel is:
 * switched on from the session menu, with its own saved size and position per orientation
 * (`macro_overlay`). Touches that start on the panel press its tiles and are not forwarded
 * to the PC as touches; a touch beside it goes to the picture as usual.
 *
 * The tiles are pressed here and edited on the Macro pad screen. Adds three buttons to the
 * session menu, after [menuAfter]: the toggle, "Macro pad layout" and "Macro pad results".
 */
class MacroOverlay(
    private val activity: Activity,
    root: FrameLayout,
    /** The view the panel is stacked directly above. */
    above: View,
    menuAfter: View,
    topInset: () -> Int,
    /** Shows the session menu, for a tile that asks for it. */
    private val showMenu: () -> Unit,
    /** Called before the layout editor opens, to fold the session menu away. */
    private val beforeEdit: () -> Unit
) : MacroPadView.Host {
    private val pad = MacroPadView(activity).apply {
        visibility = View.GONE
        panel = true
    }
    private val frame: MacroPadFrame
    private val editButton: MaterialButton
    private val historyButton: MaterialButton

    val isShown: Boolean get() = pad.visibility == View.VISIBLE
    val isEditing: Boolean get() = frame.isEditing

    init {
        pad.host = this
        root.addView(
            pad, root.indexOfChild(above) + 1,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
        frame = MacroPadFrame(root, pad, MacroFrame.OVERLAY, topInset)

        val menu = menuAfter.parent as ViewGroup
        val gap = (8 * activity.resources.displayMetrics.density).toInt()
        fun button(text: Int): MaterialButton = MaterialButton(
            activity, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
        ).apply { setText(text) }
        fun params() = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
        ).apply { marginStart = gap }

        val toggle = button(R.string.macro_overlay_toggle)
        toggle.setOnClickListener { toggle() }
        editButton = button(R.string.macro_overlay_layout)
        editButton.visibility = View.GONE
        editButton.setOnClickListener {
            if (!frame.isEditing) beforeEdit()
            frame.toggleEditor()
        }
        historyButton = button(R.string.macro_overlay_history)
        historyButton.visibility = View.GONE
        historyButton.setOnClickListener { showHistory() }
        val at = menu.indexOfChild(menuAfter) + 1
        menu.addView(toggle, at, params())
        menu.addView(editButton, at + 1, params())
        menu.addView(historyButton, at + 2, params())
    }

    /** Shows or hides the panel. */
    fun toggle() {
        val show = !isShown
        if (show) {
            reload()
            // Placed before it is shown, so it never covers more of the picture than it should.
            frame.apply()
        } else {
            frame.hideEditor()
            pad.releaseAll()
        }
        pad.visibility = if (show) View.VISIBLE else View.GONE
        editButton.visibility = pad.visibility
        historyButton.visibility = pad.visibility
    }

    fun hideEditor() = frame.hideEditor()

    private fun reload() {
        pad.applyPrefs()
        pad.setButtons(MacroRepository(activity).load())
        pad.refreshLink()
    }

    /** Reads the pad and its settings again; call on resume and when a profile arrives. */
    fun applyPrefs() {
        if (!isShown) return
        reload()
        frame.apply()
    }

    /** Lets go of everything held on the PC; call when the screen stops or pauses. */
    fun release() = pad.releaseAll()

    override fun localAction(action: String): Boolean {
        when (action) {
            MacroLocal.MENU -> showMenu()
            MacroLocal.ROTATE -> SessionUi.rotate(activity)
            // Here "close" puts the panel away; the Second screen stays.
            MacroLocal.CLOSE -> pad.post { if (isShown) toggle() }
            // The keyboard and the touchpad have their own buttons in the session menu.
            else -> return false
        }
        return true
    }

    override fun notice(text: CharSequence) {
        Toast.makeText(activity, text, Toast.LENGTH_SHORT).show()
    }

    override fun managedBy(): String = MacroPadUi.managedBy(activity)

    override fun showHistory() = MacroPadUi.showHistory(activity, pad)
}
