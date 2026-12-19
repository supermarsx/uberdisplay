package com.supermarsx.uberdisplay.settings

import android.content.SharedPreferences
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import com.supermarsx.uberdisplay.R

/**
 * The Keyboard and touchpad rows of Input settings: a row that depends on another setting is
 * shown disabled with the reason rather than hidden.
 */
object DeckPrefs {
    /** Which dependent rows are in use, from the values of the settings they depend on. */
    data class State(
        val padShare: Boolean,
        val minKey: Boolean,
        val extraPlace: Boolean,
        val palmTime: Boolean,
        val largeSize: Boolean,
        val clickUsesLatch: Boolean
    )

    /** Android-free so the rule is unit-tested. */
    fun state(
        preset: String?,
        keyboardSize: String?,
        extra: String?,
        palmTyping: Boolean,
        palmLarge: Boolean,
        stickyModifiers: Boolean
    ): State = State(
        // Custom has frames of its own; the divider belongs to the presets.
        padShare = preset != "custom",
        minKey = keyboardSize == null || keyboardSize == "auto",
        extraPlace = extra != null && extra != "none",
        palmTime = palmTyping,
        largeSize = palmLarge,
        clickUsesLatch = stickyModifiers
    )

    /** Does nothing on tabs that do not hold these rows. */
    fun wire(fragment: PreferenceFragmentCompat) {
        fragment.findPreference<Preference>("deck_preset") ?: return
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

        fun update() {
            val state = state(
                preset = prefs.getString("deck_preset", "below"),
                keyboardSize = prefs.getString("deck_kbd_size", "auto"),
                extra = prefs.getString("deck_extra", "none"),
                palmTyping = prefs.getBoolean("deck_palm_typing", true),
                palmLarge = prefs.getBoolean("deck_palm_large", true),
                stickyModifiers = prefs.getBoolean("kbd_sticky_mods", true)
            )
            row("deck_pad_share", state.padShare, R.string.pref_deck_pad_share_off, R.string.pref_deck_pad_share_summary)
            row("deck_min_key", state.minKey, R.string.pref_deck_min_key_off, R.string.pref_deck_min_key_summary)
            row("deck_extra_side", state.extraPlace, R.string.pref_deck_extra_off, null)
            row("deck_extra_size", state.extraPlace, R.string.pref_deck_extra_off, R.string.pref_deck_extra_size_summary)
            row("deck_palm_ms", state.palmTime, R.string.pref_deck_palm_ms_off, R.string.pref_deck_palm_ms_summary)
            row(
                "deck_palm_large_dp", state.largeSize,
                R.string.pref_deck_palm_large_dp_off, R.string.pref_deck_palm_large_dp_summary
            )
            row(
                "deck_click_uses_latch", state.clickUsesLatch,
                R.string.pref_deck_click_uses_latch_off, R.string.pref_deck_click_uses_latch_summary
            )
        }

        update()
        // Follows the stored values, so a reset, an import or a synced profile is covered too.
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key == null || key.startsWith("deck_") || key == "kbd_sticky_mods") update()
        }
        fragment.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                prefs.registerOnSharedPreferenceChangeListener(listener)
                update()
            }

            override fun onStop(owner: LifecycleOwner) {
                prefs.unregisterOnSharedPreferenceChangeListener(listener)
            }
        })
    }
}
