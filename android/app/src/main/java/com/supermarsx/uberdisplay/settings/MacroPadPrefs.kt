package com.supermarsx.uberdisplay.settings

import android.content.SharedPreferences
import android.widget.Toast
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.MacroPadSettings
import com.supermarsx.uberdisplay.ui.MacroPadFrame

/**
 * The Macro pad rows of Input settings: a row that is not in use is shown disabled with the
 * reason rather than hidden, and "Reset pad layout" puts the pad's saved frames back.
 */
object MacroPadPrefs {
    private const val KEY_LAYOUT_RESET = "macro_layout_reset"

    fun wire(fragment: PreferenceFragmentCompat) {
        if (fragment.findPreference<Preference>(MacroPadSettings.KEY_COLUMNS) == null) return
        val context = fragment.requireContext()
        val prefs = fragment.preferenceManager.sharedPreferences ?: return

        /** Enabled with its usual summary ([summary], or the chosen entry), else disabled with [reason]. */
        fun row(key: String, reason: Int?, summary: Int? = null, list: Boolean = false) {
            fragment.findPreference<Preference>(key)?.apply {
                isEnabled = reason == null
                when {
                    reason != null -> setSummary(reason)
                    summary != null -> setSummary(summary)
                    list -> setSummary("%s")
                    else -> setSummary(null)
                }
            }
        }

        fun update() {
            if (!fragment.isAdded) return
            val settings = MacroPadSettings.read(prefs)
            val needsLabels = if (settings.showLabels) null else R.string.pref_macro_needs_labels
            val needsIcons = if (settings.showIcons) null else R.string.pref_macro_needs_icons
            row(
                MacroPadSettings.KEY_SIZE,
                if (settings.columns > 0) R.string.pref_macro_size_unused else null, list = true
            )
            row(MacroPadSettings.KEY_SHOW_SUB, needsLabels, R.string.pref_macro_show_sub_summary)
            row(MacroPadSettings.KEY_LABEL_SCALE, needsLabels)
            row(MacroPadSettings.KEY_ICON_SCALE, needsIcons)
            // The choice stays open while locked, but "Edit" does nothing then: say so.
            fragment.findPreference<Preference>(MacroPadSettings.KEY_LONG_PRESS)?.apply {
                if (settings.locked && settings.longPress == MacroPadSettings.LONG_EDIT) {
                    setSummary(R.string.pref_macro_long_press_locked)
                } else {
                    setSummary("%s")
                }
            }
        }

        fragment.findPreference<Preference>(KEY_LAYOUT_RESET)?.setOnPreferenceClickListener {
            MacroPadFrame.resetAll(prefs)
            Toast.makeText(context, R.string.macro_layout_reset_done, Toast.LENGTH_SHORT).show()
            true
        }

        // Follows every way a value can change: by hand, by a reset, or by a synced profile.
        // SharedPreferences keeps its listeners weakly; the observer below keeps this one alive.
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key == null || key.startsWith("macro_")) update()
        }
        fragment.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onCreate(owner: LifecycleOwner) = prefs.registerOnSharedPreferenceChangeListener(listener)

            override fun onDestroy(owner: LifecycleOwner) = prefs.unregisterOnSharedPreferenceChangeListener(listener)
        })
        update()
    }
}
