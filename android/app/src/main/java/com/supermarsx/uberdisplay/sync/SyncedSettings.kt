package com.supermarsx.uberdisplay.sync

import com.supermarsx.uberdisplay.settings.SettingsDefaults
import com.supermarsx.uberdisplay.settings.SettingsProfile

/**
 * Which settings follow the user from tablet to tablet through the host: the macro pad,
 * the on-screen keyboard (layout, behaviour and frame), pen settings, the touchpad, touch
 * gestures and appearance.
 *
 * Everything else stays on the tablet: connection settings (port, allowed PCs, approvals),
 * video and screen settings, the tablet's name and id, and what belongs to this tablet's
 * own hardware (pen offset and edge calibration, the SonarPen accessory).
 */
object SyncedSettings {
    /** The macro pad is stored under this key and travels as the document's `macros`. */
    const val MACRO_DECK_KEY = "macro_deck"

    private val APPEARANCE = setOf("app_theme", "backdrop_enabled", "backdrop_fade")
    private val MACRO_PAD = setOf("macro_size", "macro_hold_ms", "macro_gap_ms")

    /** Calibrated against one tablet's digitizer, so wrong on any other. */
    private val PEN_LOCAL = setOf("pen_offset_x", "pen_offset_y", "pen_margin_x", "pen_margin_y")

    /** True when the setting stored under [key] is part of the synced profile. */
    fun isSynced(key: String): Boolean = when {
        key in APPEARANCE || key in MACRO_PAD -> true
        // Every macro pad setting. Not the pad itself (it travels as `macros`), and not where
        // the pad sits on this device's screen, which is saved per device and orientation.
        key.startsWith("macro_") ->
            key != MACRO_DECK_KEY && !com.supermarsx.uberdisplay.input.MacroFrame.isKey(key)
        key.startsWith("kbd_") -> true
        key.startsWith("touchpad_") -> true
        // Keyboard and touchpad: its settings and its saved Custom frames.
        key.startsWith("deck_") -> true
        // Touch gestures on the Second screen: the mode, every gesture's action, the thresholds.
        key.startsWith("gesture_") -> true
        key.startsWith("pen_") -> key !in PEN_LOCAL
        else -> false
    }

    /** True when a change to [key] changes the profile (a setting, or the macro pad itself). */
    fun affectsProfile(key: String): Boolean = key == MACRO_DECK_KEY || isSynced(key)

    /** The part of [schema] that is synced. */
    fun schema(schema: Map<String, SettingsDefaults.Spec>): Map<String, SettingsDefaults.Spec> =
        schema.filterKeys { isSynced(it) }

    /**
     * The synced settings with the value in effect: what is stored, else the default. Listing
     * defaults too is what lets a "reset to default" on one tablet reach the others. Keyboard
     * frame keys have no default and are listed only when stored. Nothing that is not synced
     * is ever returned, whatever [stored] holds.
     */
    fun select(
        stored: Map<String, *>,
        schema: Map<String, SettingsDefaults.Spec>
    ): Map<String, Any> {
        val out = sortedMapOf<String, Any>()
        for (spec in schema.values) {
            if (!isSynced(spec.key)) continue
            val value = stored[spec.key]
            out[spec.key] = when (spec.type) {
                SettingsDefaults.Type.BOOL -> value as? Boolean ?: (spec.default == true)
                SettingsDefaults.Type.INT -> value as? Int ?: (spec.default as? Int ?: 0)
                SettingsDefaults.Type.TEXT -> value as? String ?: (spec.default as? String).orEmpty()
            }
        }
        for ((key, value) in stored) {
            if (SettingsProfile.isFrameKey(key) && isSynced(key) && value is Int) out[key] = value
        }
        return out
    }

    /** The part of a received document this tablet may apply. */
    fun accept(incoming: Map<String, Any>): Map<String, Any> = incoming.filterKeys { isSynced(it) }

    /**
     * Keyboard frame keys stored here that a received document does not list: the sender has
     * the frame at its default, so they are removed rather than left behind.
     */
    fun staleFrameKeys(stored: Map<String, *>, incoming: Map<String, Any>): List<String> =
        stored.keys.filter { SettingsProfile.isFrameKey(it) && it !in incoming }.sorted()
}
