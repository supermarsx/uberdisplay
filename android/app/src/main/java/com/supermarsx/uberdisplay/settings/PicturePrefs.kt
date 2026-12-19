package com.supermarsx.uberdisplay.settings

import androidx.preference.ListPreference
import androidx.preference.PreferenceFragmentCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.picture.PictureMode
import com.supermarsx.uberdisplay.ui.PictureController

/** The Picture rows of Display settings: the two rows that depend on the picture mode. */
object PicturePrefs {
    /** Does nothing on tabs that do not hold these rows. */
    fun wire(fragment: PreferenceFragmentCompat) {
        val mode = fragment.findPreference<ListPreference>(PictureController.KEY_MODE) ?: return
        val anchor = fragment.findPreference<ListPreference>(PictureController.KEY_ANCHOR)
        val zoom = fragment.findPreference<ListPreference>(PictureController.KEY_ZOOM)

        fun update(value: String?) {
            val chosen = PictureMode.of(value)
            // Shown disabled with the reason rather than hidden.
            anchor?.apply {
                isEnabled = chosen == PictureMode.FIT || chosen == PictureMode.ZOOM
                if (isEnabled) setSummary("%s") else setSummary(R.string.pref_picture_anchor_off)
            }
            zoom?.apply {
                isEnabled = chosen == PictureMode.ZOOM
                if (isEnabled) setSummary("%s") else setSummary(R.string.pref_picture_zoom_off)
            }
        }
        update(mode.value)
        mode.setOnPreferenceChangeListener { _, value ->
            update(value as? String)
            true
        }
    }
}
