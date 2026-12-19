package com.supermarsx.uberdisplay.input

import android.content.SharedPreferences
import android.view.KeyEvent

/**
 * Changing the keyboard language from the keyboard itself: which layouts the language key
 * steps through, where the choice is stored for each mode, and the favourites and recents of
 * the picker. Lists are stored as comma separated layout ids.
 */
object KeyboardSwitcher {
    const val PREF_ENABLED = "kbd_locale_enabled"
    const val PREF_PER_MODE = "kbd_locale_per_mode"
    const val PREF_FAVORITES = "kbd_locale_favorites"
    const val PREF_RECENTS = "kbd_locale_recents"
    const val PREF_LANG_KEY = "kbd_lang_key"
    const val PREF_SPACE_SWIPE = "kbd_space_swipe"

    /** The Keyboard screen; its layout is the shared one. */
    const val MODE_KEYBOARD = "keyboard"

    /** The Keyboard and touchpad screen. */
    const val MODE_DECK = "deck"

    /** The keyboard panel over the Second screen. */
    const val MODE_OVERLAY = "overlay"

    const val MAX_RECENTS = 6

    /** The setting that holds the layout of [mode]: the shared one unless modes are separate. */
    fun localeKey(perMode: Boolean, mode: String): String =
        if (!perMode || mode == MODE_KEYBOARD) KeyboardLocaleSet.PREF else KeyboardLocaleSet.PREF + "_" + mode

    fun ids(text: String?): List<String> =
        text.orEmpty().split(',').map { it.trim() }.filter { it.isNotEmpty() }.distinct()

    fun join(ids: List<String>): String = ids.distinct().joinToString(",")

    /**
     * The layouts the language key steps through, in order. The stored list is used as it
     * is, without ids that are no longer shipped. An empty list means the layout in use
     * followed by the usual one for the language of the device.
     */
    fun enabled(setting: String?, current: String?, device: String?, known: (String) -> Boolean): List<String> {
        val stored = ids(setting).filter(known)
        if (stored.isNotEmpty()) return stored
        return listOfNotNull(current, device).filter(known).distinct()
    }

    /**
     * The layout [step] places after [current] in [enabled], going round at the ends. A
     * layout that is not in the list is followed by the first (or, backwards, the last).
     * Null when there is nothing else to change to.
     */
    fun next(enabled: List<String>, current: String?, step: Int = 1): String? {
        if (enabled.isEmpty()) return null
        val at = enabled.indexOf(current)
        if (at < 0) return if (step >= 0) enabled.first() else enabled.last()
        if (enabled.size == 1) return null
        return enabled[Math.floorMod(at + step, enabled.size)]
    }

    /** [recents] with [id] moved to the front, at most [max] long. */
    fun pushRecent(recents: List<String>, id: String, max: Int = MAX_RECENTS): List<String> =
        (listOf(id) + recents.filter { it != id }).take(max)

    /** [list] without [id] when it has it, else with [id] at the end. */
    fun toggle(list: List<String>, id: String): List<String> = if (id in list) list - id else list + id

    /** [list] with the entry at [index] moved [delta] places; unchanged at the ends. */
    fun move(list: List<String>, index: Int, delta: Int): List<String> {
        val to = index + delta
        if (index !in list.indices || to !in list.indices) return list
        return list.toMutableList().apply { add(to, removeAt(index)) }
    }

    /**
     * What a switch to [id] in [mode] writes: the layout of the mode (the shared setting
     * unless modes are separate) and the recents with [id] first.
     */
    fun switchEdits(perMode: Boolean, mode: String, id: String, recents: String?): Map<String, String> = mapOf(
        localeKey(perMode, mode) to id,
        PREF_RECENTS to join(pushRecent(ids(recents), id))
    )

    /** The stored layout setting of [mode]; a mode without its own falls back to the shared one. */
    fun stored(prefs: SharedPreferences, mode: String): String {
        val shared = prefs.getString(KeyboardLocaleSet.PREF, KeyboardLocaleSet.AUTO) ?: KeyboardLocaleSet.AUTO
        val key = localeKey(prefs.getBoolean(PREF_PER_MODE, false), mode)
        return if (key == KeyboardLocaleSet.PREF) shared else prefs.getString(key, null) ?: shared
    }

    /** Stores a switch to [id] in [mode]. */
    fun store(prefs: SharedPreferences, mode: String, id: String) {
        val edits = switchEdits(prefs.getBoolean(PREF_PER_MODE, false), mode, id, prefs.getString(PREF_RECENTS, ""))
        val editor = prefs.edit()
        for ((key, value) in edits) editor.putString(key, value)
        editor.apply()
    }
}

/**
 * The key codes that go to the PC. Control and Command (the Windows key) trade places when
 * the board and the PC are of different families and "Command acts as" is Ctrl: on an Apple
 * board driving Windows or Linux, Command sends Ctrl and Control sends the Windows key; on a
 * PC board driving a Mac, Ctrl sends Command and the Windows key sends Control. Option and
 * Alt are the same key and are never changed.
 *
 * A key is let go with the code it went down with, also when the mapping changed in between,
 * so the PC is never left with a modifier held.
 */
class KeyOutput {
    var swapCommand = false
    private val sent = HashMap<Int, Int>()

    /** The code to send for [code] going [down] or up. */
    fun send(code: Int, down: Boolean): Int {
        if (down) {
            val out = if (swapCommand) swapped(code) else code
            sent[code] = out
            return out
        }
        return sent.remove(code) ?: if (swapCommand) swapped(code) else code
    }

    companion object {
        const val COMMAND_AS_CTRL = "ctrl"
        const val COMMAND_AS_WIN = "win"

        fun swapped(code: Int): Int = when (code) {
            KeyEvent.KEYCODE_CTRL_LEFT -> KeyEvent.KEYCODE_META_LEFT
            KeyEvent.KEYCODE_META_LEFT -> KeyEvent.KEYCODE_CTRL_LEFT
            KeyEvent.KEYCODE_CTRL_RIGHT -> KeyEvent.KEYCODE_META_RIGHT
            KeyEvent.KEYCODE_META_RIGHT -> KeyEvent.KEYCODE_CTRL_RIGHT
            else -> code
        }

        /** True when Control and Command trade places; see the class comment. */
        fun swaps(appleBoard: Boolean, hostIsMac: Boolean, commandAs: String?): Boolean =
            appleBoard != hostIsMac && commandAs != COMMAND_AS_WIN

        /**
         * The codes to let go of when the layout changes or the keyboard goes away: every key
         * still down on the PC, then the latched modifiers, each once.
         */
        fun releaseOrder(held: Collection<Int>, latched: Collection<Int>): List<Int> =
            (held.filter { it != 0 } + latched).distinct()
    }
}
