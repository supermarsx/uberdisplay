package com.supermarsx.uberdisplay.input

import android.content.Context
import androidx.preference.PreferenceManager
import org.json.JSONArray
import org.json.JSONObject

/** One button on the macro pad. [keys] uses the [Macro] shortcut syntax. */
data class MacroButton(val label: String, val keys: String, val color: String = "plain")

/** Stores the macro pad as JSON in the app preferences. */
class MacroRepository(context: Context) {
    private val prefs = PreferenceManager.getDefaultSharedPreferences(context)

    fun load(): MutableList<MacroButton> {
        val raw = prefs.getString(KEY, null) ?: return defaults().toMutableList()
        return try {
            val array = JSONArray(raw)
            MutableList(array.length()) { index ->
                val item = array.getJSONObject(index)
                MacroButton(
                    item.optString("label"),
                    item.optString("keys"),
                    item.optString("color", "plain")
                )
            }
        } catch (_: org.json.JSONException) {
            defaults().toMutableList()
        }
    }

    fun save(buttons: List<MacroButton>) {
        val array = JSONArray()
        for (button in buttons) {
            array.put(
                JSONObject()
                    .put("label", button.label)
                    .put("keys", button.keys)
                    .put("color", button.color)
            )
        }
        prefs.edit().putString(KEY, array.toString()).apply()
    }

    fun reset(): MutableList<MacroButton> {
        prefs.edit().remove(KEY).apply()
        return defaults().toMutableList()
    }

    companion object {
        private const val KEY = "macro_deck"

        fun defaults(): List<MacroButton> = listOf(
            MacroButton("Copy", "Ctrl+C", "accent"),
            MacroButton("Paste", "Ctrl+V", "accent"),
            MacroButton("Cut", "Ctrl+X", "accent"),
            MacroButton("Undo", "Ctrl+Z", "gold"),
            MacroButton("Redo", "Ctrl+Y", "gold"),
            MacroButton("Save", "Ctrl+S", "ok"),
            MacroButton("Select all", "Ctrl+A"),
            MacroButton("Find", "Ctrl+F"),
            MacroButton("Switch app", "Alt+Tab"),
            MacroButton("Desktop", "Win+D"),
            MacroButton("Snip", "Win+Shift+S"),
            MacroButton("Lock", "Win+L", "danger"),
            MacroButton("Play / pause", "PlayPause"),
            MacroButton("Previous", "Prev"),
            MacroButton("Next", "Next"),
            MacroButton("Mute", "Mute"),
            MacroButton("Volume −", "VolDown"),
            MacroButton("Volume +", "VolUp")
        )
    }
}
