package com.supermarsx.uberdisplay.settings

import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import androidx.preference.TwoStatePreference
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.ui.TouchFeedbackView

/**
 * The Touch feedback rows of Display settings: the rows that depend on the two switches are
 * shown disabled with the reason rather than hidden.
 */
object TouchFeedbackPrefs {
    fun wire(fragment: PreferenceFragmentCompat) {
        val touch = fragment.findPreference<TwoStatePreference>(TouchFeedbackView.KEY_ENABLED) ?: return
        val pen = fragment.findPreference<TwoStatePreference>(TouchFeedbackView.KEY_PEN)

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

        fun update(touchOn: Boolean, penOn: Boolean) {
            val any = touchOn || penOn
            row(TouchFeedbackView.KEY_STYLE, touchOn, R.string.pref_touch_feedback_style_off, null)
            row(TouchFeedbackView.KEY_SIZE, any, R.string.pref_touch_feedback_off, null)
            row(TouchFeedbackView.KEY_COLOR, any, R.string.pref_touch_feedback_off, null)
            row(
                TouchFeedbackView.KEY_OPACITY, any, R.string.pref_touch_feedback_off,
                R.string.pref_touch_feedback_opacity_summary
            )
            row(
                TouchFeedbackView.KEY_UNSENT_ONLY, any, R.string.pref_touch_feedback_off,
                R.string.pref_touch_feedback_unsent_only_summary
            )
        }

        update(touch.isChecked, pen?.isChecked ?: false)
        touch.setOnPreferenceChangeListener { _, value ->
            update(value == true, pen?.isChecked ?: false)
            true
        }
        pen?.setOnPreferenceChangeListener { _, value ->
            update(touch.isChecked, value == true)
            true
        }
    }
}
