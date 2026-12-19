package com.supermarsx.uberdisplay.ui

import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.LinearLayout
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.R

/**
 * Keyboard and touchpad as two panels over the Second screen, switched on together from the
 * session menu. The panels are a [DeckPanel], so typing and the pad follow the same rules as
 * on the Keyboard and touchpad screen; each panel has its own saved frame per orientation
 * (`deck_ov_kbd`, `deck_ov_pad`). A touch beside the panels goes to the picture as usual.
 *
 * Adds its own two buttons to the session menu, after [menuAfter].
 */
class DeckOverlay(
    root: FrameLayout,
    /** The view the panels are stacked directly above. */
    above: View,
    menuAfter: View,
    topInset: () -> Int,
    /** Called before the panels show, to put away the separate keyboard and touchpad panels. */
    private val beforeShow: () -> Unit,
    /** Called before the layout editor opens, to fold the session menu away. */
    private val beforeEdit: () -> Unit
) {
    private val context = root.context
    private val panel = DeckPanel(root, overlay = true, insertAt = root.indexOfChild(above) + 1, topInset = topInset)
    private val editButton: MaterialButton
    private val languageButton: MaterialButton

    val isShown: Boolean get() = panel.isShown
    val isEditing: Boolean get() = panel.isEditing

    init {
        val menu = menuAfter.parent as ViewGroup
        val gap = (8 * context.resources.displayMetrics.density).toInt()
        fun button(text: Int): MaterialButton = MaterialButton(
            context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
        ).apply { setText(text) }
        fun params() = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
        ).apply { marginStart = gap }

        val toggle = button(R.string.deck_overlay_toggle)
        toggle.setOnClickListener { toggle() }
        editButton = button(R.string.deck_overlay_edit)
        editButton.visibility = View.GONE
        editButton.setOnClickListener {
            if (!panel.isEditing) beforeEdit()
            panel.editLayout()
        }
        panel.onEditingChanged = {
            editButton.setText(if (panel.isEditing) R.string.frame_done else R.string.deck_overlay_edit)
        }
        // The keyboard language, also reachable from the language key on the keyboard.
        languageButton = button(R.string.kbd_locale_button)
        languageButton.visibility = View.GONE
        languageButton.setOnClickListener { panel.keyboard.showLayoutPicker() }
        val at = menu.indexOfChild(menuAfter) + 1
        menu.addView(toggle, at, params())
        menu.addView(editButton, at + 1, params())
        menu.addView(languageButton, at + 2, params())
    }

    /** Shows or hides both panels. */
    fun toggle() {
        val show = !isShown
        if (show) beforeShow()
        panel.setShown(show)
        if (show) renderAvailability()
        editButton.visibility = if (show) View.VISIBLE else View.GONE
        languageButton.visibility = if (show) View.VISIBLE else View.GONE
    }

    fun hideEditor() = panel.stopEditing()

    /** Reads the settings again; call on resume and when a profile arrives. */
    fun applyPrefs() {
        if (!isShown) return
        panel.applyPrefs()
        renderAvailability()
    }

    /** Lets go of every key and button held on the PC; call when the screen stops or pauses. */
    fun release() {
        if (isShown) panel.release()
    }

    private fun renderAvailability() {
        panel.renderAvailability(SessionUi.link() == SessionUi.Link.LINKED)
    }
}
