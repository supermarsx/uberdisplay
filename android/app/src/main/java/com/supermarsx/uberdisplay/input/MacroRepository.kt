package com.supermarsx.uberdisplay.input

import android.content.Context
import androidx.preference.PreferenceManager

/**
 * Stores the macro pad as JSON in the app preferences. The format, and what is kept of a
 * pad written by a newer app or by the PC, is described in `MacroPadModel.kt`.
 */
class MacroRepository(context: Context) {
    private val prefs = PreferenceManager.getDefaultSharedPreferences(context)

    fun load(): MutableList<MacroButton> {
        val raw = prefs.getString(KEY, null) ?: return defaults().toMutableList()
        return (MacroPadFormat.parse(raw) ?: defaults()).toMutableList()
    }

    fun save(buttons: List<MacroButton>) {
        prefs.edit().putString(KEY, MacroPadFormat.write(buttons)).apply()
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
