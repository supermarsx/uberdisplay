package com.supermarsx.uberdisplay.settings

import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.ui.TouchFeedbackView

/**
 * The Touchpad layout and appearance rows of Input settings: a row that depends on another
 * setting is shown disabled with the reason rather than hidden.
 */
object TouchpadLayoutPrefs {
    /** Which dependent rows are in use, from the values of the settings they depend on. */
    data class State(
        val buttonsSize: Boolean,
        val scrollSide: Boolean,
        val scrollWidth: Boolean,
        val border: Boolean
    )

    /** Android-free so the rule is unit-tested. */
    fun state(
        buttons: String?,
        outside: String?,
        scrollStrip: Boolean,
        edgeScroll: Boolean,
        style: String?
    ): State {
        val scrollShown = scrollStrip || outside == "scroll"
        return State(
            buttonsSize = (buttons != null && buttons != "hidden") || outside == "buttons",
            scrollSide = scrollShown || edgeScroll,
            scrollWidth = scrollShown,
            border = style != "outline"
        )
    }

    /** Does nothing on tabs that do not hold these rows. */
    fun wire(fragment: PreferenceFragmentCompat) {
        fragment.findPreference<Preference>("touchpad_outside") ?: return
        val prefs = fragment.preferenceManager.sharedPreferences ?: return

        fun row(key: String, on: Boolean, offReason: Int, summary: Int?) {
            fragment.findPreference<Preference>(key)?.apply {
                isEnabled = on
                when {
                    !on -> setSummary(offReason)
                    summary != null -> setSummary(summary)
                    // A list row shows its current choice.
                    else -> setSummary("%s")
                }
            }
        }

        /** [changed] holds the one value that is being set and is not stored yet. */
        fun update(changed: Pair<String, Any?>? = null) {
            fun text(key: String, default: String): String? =
                if (changed?.first == key) changed.second as? String else prefs.getString(key, default)

            fun flag(key: String, default: Boolean): Boolean =
                if (changed?.first == key) changed.second == true else prefs.getBoolean(key, default)

            val state = state(
                buttons = text("touchpad_buttons", "hidden"),
                outside = text("touchpad_outside", "none"),
                scrollStrip = flag("touchpad_scroll_strip", false),
                edgeScroll = flag("touchpad_edge_scroll", false),
                style = text("touchpad_style", "motif")
            )
            row(
                "touchpad_buttons_size", state.buttonsSize, R.string.pref_touchpad_buttons_size_off,
                R.string.pref_touchpad_buttons_size_summary
            )
            row("touchpad_scroll_side", state.scrollSide, R.string.pref_touchpad_scroll_side_off, null)
            row(
                "touchpad_scroll_width", state.scrollWidth, R.string.pref_touchpad_scroll_width_off,
                R.string.pref_touchpad_scroll_width_summary
            )
            row(
                "touchpad_border", state.border, R.string.pref_touchpad_border_off,
                R.string.pref_touchpad_border_summary
            )
            // The marks themselves are switched on in Display settings.
            val marks = prefs.getBoolean(TouchFeedbackView.KEY_ENABLED, true) ||
                prefs.getBoolean(TouchFeedbackView.KEY_PEN, true)
            row(
                "touchpad_feedback", marks, R.string.pref_touchpad_feedback_off,
                R.string.pref_touchpad_feedback_summary
            )
        }

        update()
        for (key in listOf(
            "touchpad_buttons", "touchpad_outside", "touchpad_scroll_strip", "touchpad_edge_scroll", "touchpad_style"
        )) {
            fragment.findPreference<Preference>(key)?.setOnPreferenceChangeListener { _, value ->
                update(key to value)
                true
            }
        }
    }
}
