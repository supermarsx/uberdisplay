package com.supermarsx.uberdisplay.settings

import android.content.SharedPreferences
import android.widget.Toast
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.preference.EditTextPreference
import androidx.preference.ListPreference
import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.input.PenButtonMap

/**
 * The pen side-button rows of the Pen settings: each gesture has an action, and a key
 * combination and a macro that only one action each reads. Those two stay on screen and are
 * greyed out with the reason while another action is chosen.
 */
object PenButtonPrefs {
    private class Slot(val action: String, val keys: String, val macro: String, val default: String)

    private val slots = listOf(
        Slot(
            PenButtonMap.KEY_CLICK, PenButtonMap.KEY_CLICK_KEYS, PenButtonMap.KEY_CLICK_MACRO,
            PenButtonMap.DEFAULT_CLICK
        ),
        Slot(
            PenButtonMap.KEY_DOUBLE, PenButtonMap.KEY_DOUBLE_KEYS, PenButtonMap.KEY_DOUBLE_MACRO,
            PenButtonMap.DEFAULT_DOUBLE
        ),
        Slot(
            PenButtonMap.KEY_LONG, PenButtonMap.KEY_LONG_KEYS, PenButtonMap.KEY_LONG_MACRO,
            PenButtonMap.DEFAULT_LONG
        )
    )

    /** Does nothing on tabs that do not hold these rows. */
    fun wire(fragment: PreferenceFragmentCompat) {
        if (fragment.findPreference<Preference>(PenButtonMap.KEY_CLICK) == null) return
        val context = fragment.requireContext()
        val prefs = fragment.preferenceManager.sharedPreferences ?: return

        fun actionOf(slot: Slot): String = prefs.getString(slot.action, null) ?: slot.default

        for (slot in slots) {
            fragment.findPreference<EditTextPreference>(slot.keys)?.let { pref ->
                pref.summaryProvider = Preference.SummaryProvider<EditTextPreference> {
                    val text = it.text.orEmpty().trim()
                    when {
                        actionOf(slot) != PenButtonMap.ACTION_KEYS -> context.getString(R.string.pen_button_keys_unused)
                        text.isEmpty() -> context.getString(R.string.pen_button_keys_empty)
                        else -> text
                    }
                }
            }
            fragment.findPreference<ListPreference>(slot.macro)?.let { pref ->
                fillMacros(pref)
                pref.summaryProvider = Preference.SummaryProvider<ListPreference> {
                    val label = it.value.orEmpty()
                    when {
                        actionOf(slot) != PenButtonMap.ACTION_MACRO -> context.getString(R.string.pen_button_macro_unused)
                        label.isEmpty() -> context.getString(R.string.pen_button_macro_unset)
                        else -> it.entry ?: label
                    }
                }
                // The macro pad may have been edited since this tab was built.
                pref.setOnPreferenceClickListener {
                    fillMacros(pref)
                    false
                }
            }
        }
        // Refuse a combination the sender could not play back (the click and double-click
        // rows get the same check with the other shortcut settings).
        fragment.findPreference<Preference>(PenButtonMap.KEY_LONG_KEYS)?.setOnPreferenceChangeListener { _, value ->
            val text = (value as? String).orEmpty().trim()
            val ok = text.isEmpty() || Macro.isValid(text)
            if (!ok) Toast.makeText(context, R.string.macro_keys_invalid, Toast.LENGTH_SHORT).show()
            ok
        }

        fun refresh() {
            for (slot in slots) {
                val action = actionOf(slot)
                fragment.findPreference<EditTextPreference>(slot.keys)?.let { pref ->
                    pref.isEnabled = action == PenButtonMap.ACTION_KEYS
                    // Asks the provider again; the text itself did not change.
                    pref.summaryProvider = pref.summaryProvider
                }
                fragment.findPreference<ListPreference>(slot.macro)?.let { pref ->
                    pref.isEnabled = action == PenButtonMap.ACTION_MACRO
                    pref.summaryProvider = pref.summaryProvider
                }
            }
        }
        refresh()

        // Follows every way the action can change: its own list, a reset, a profile from the PC.
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (slots.any { it.action == key } && fragment.isAdded) refresh()
        }
        fragment.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                prefs.registerOnSharedPreferenceChangeListener(listener)
                refresh()
            }

            override fun onStop(owner: LifecycleOwner) {
                prefs.unregisterOnSharedPreferenceChangeListener(listener)
            }
        })
    }

    /** The macro pad's buttons by label, plus "none" and a chosen macro that has since gone. */
    private fun fillMacros(pref: ListPreference) {
        val context = pref.context
        val labels = MacroRepository(context).load().map { it.label }.filter { it.isNotBlank() }.distinct()
        val entries = ArrayList<CharSequence>()
        val values = ArrayList<CharSequence>()
        entries.add(context.getString(R.string.pen_button_macro_unset))
        values.add("")
        for (label in labels) {
            entries.add(label)
            values.add(label)
        }
        val chosen = pref.value.orEmpty()
        if (chosen.isNotEmpty() && chosen !in labels) {
            entries.add(context.getString(R.string.pen_button_macro_missing, chosen))
            values.add(chosen)
        }
        pref.entries = entries.toTypedArray()
        pref.entryValues = values.toTypedArray()
    }
}
