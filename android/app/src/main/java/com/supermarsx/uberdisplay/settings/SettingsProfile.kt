package com.supermarsx.uberdisplay.settings

import android.content.SharedPreferences
import com.supermarsx.uberdisplay.input.MacroButton
import com.supermarsx.uberdisplay.input.MacroPadFormat
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/**
 * Settings as one portable document, for export, import and (later) syncing the same blob
 * between tablets through the host.
 *
 * Shape, version 1:
 * ```json
 * {
 *   "format": "uberdisplay-settings",
 *   "version": 1,
 *   "device": "SM-X910",
 *   "settings": { "connection_port": "1445", "pen_hover": true, "pen_offset_x": -4 },
 *   "macros": [ { "label": "Copy", "keys": "Ctrl+C", "color": "accent" } ]
 * }
 * ```
 * - `settings` maps a preference key to its stored value: JSON `true`/`false` for switches,
 *   a whole number for sliders, a string for lists and text. Keys are the same as in
 *   `res/xml/prefs_*.xml`, plus the keyboard frame keys (`kbd_full_*`, `kbd_overlay_*`).
 * - `macros` is the macro pad in order; it replaces the pad on import. Omit it to leave
 *   the pad alone. A button may carry more fields than the three shown (icon, page, size,
 *   a host action and so on, see `MacroPadModel.kt`); all of them travel.
 * - `device` is informational (the friendly name of the tablet that wrote the file).
 * - Never exported, and ignored on import: whether the first-run guide was finished, and
 *   the list of approved PCs, which belong to one tablet.
 *
 * A reader must reject a different `format` or a `version` newer than it knows, skip keys
 * it does not know, and skip values of the wrong type instead of failing.
 */
object SettingsProfile {
    const val FORMAT = "uberdisplay-settings"
    const val VERSION = 1

    /**
     * Keys that stay on this tablet: its id, the PCs it has met and the bookkeeping of
     * profile sync. The macro pad travels as `macros` instead.
     */
    val EXCLUDED = setOf(
        "onboarding_done", "connection_approved_hosts", "macro_deck", "device_id", "hosts_seen", "profile_sync_off_hosts",
        "profile_timestamp_ms", "profile_fingerprint", "profile_received_schema",
        "profile_received_fingerprint", "profile_sync_last_ms", "profile_sync_last_kind"
    )

    class Profile(val settings: Map<String, Any>, val macros: List<MacroButton>?, val device: String)

    /** What an import would do. */
    class Plan(
        val changes: Map<String, Any>,
        val unchanged: Int,
        val skipped: List<String>,
        val macros: List<MacroButton>?
    )

    class InvalidProfile(message: String) : Exception(message)

    // region pure logic

    /** The stored values worth exporting: supported types only, without [EXCLUDED]. */
    fun exportable(all: Map<String, *>): Map<String, Any> {
        val out = sortedMapOf<String, Any>()
        for ((key, value) in all) {
            if (key in EXCLUDED) continue
            if (value is Boolean || value is Int || value is String) out[key] = value
        }
        return out
    }

    /** Keys the app stores without a row in the preference XML. */
    fun isFrameKey(key: String): Boolean =
        ((key.startsWith("kbd_full_") || key.startsWith("kbd_overlay_")) &&
            key.substringAfterLast('_') in setOf("width", "height", "opacity", "anchor")) ||
            // The touchpad's saved layouts, one per screen and orientation.
            ((key.startsWith("touchpad_full_") || key.startsWith("touchpad_overlay_")) &&
                key.substringAfterLast('_') in setOf("width", "height", "opacity", "anchor", "x", "y")) ||
            // The Custom frames of Keyboard and touchpad, stored the way the touchpad's are.
            (DECK_FRAME_PREFIXES.any { key.startsWith(it + "_land_") || key.startsWith(it + "_port_") } &&
                key.substringAfterLast('_') in setOf("width", "height", "opacity", "anchor", "x", "y"))

    private val DECK_FRAME_PREFIXES = listOf("deck_kbd", "deck_pad", "deck_ov_kbd", "deck_ov_pad")

    /**
     * Compares [incoming] with what is stored now. A key is applied only when [schema] (or
     * the frame keys) knows it and the value has the stored type.
     */
    fun plan(
        incoming: Map<String, Any>,
        current: Map<String, *>,
        schema: Map<String, SettingsDefaults.Type>,
        macros: List<MacroButton>? = null,
        currentMacros: List<MacroButton>? = null
    ): Plan {
        val changes = sortedMapOf<String, Any>()
        val skipped = ArrayList<String>()
        var unchanged = 0
        for ((key, raw) in incoming) {
            val type = schema[key] ?: if (isFrameKey(key)) SettingsDefaults.Type.INT else null
            val value: Any? = when {
                key in EXCLUDED || type == null -> null
                type == SettingsDefaults.Type.BOOL -> raw as? Boolean
                type == SettingsDefaults.Type.INT -> wholeNumber(raw)
                else -> raw as? String
            }
            when {
                value == null -> skipped.add(key)
                current[key] == value -> unchanged++
                else -> changes[key] = value
            }
        }
        // A button that can do nothing (no shortcut the sender can play, no other action).
        val validMacros = macros?.filter { MacroPadFormat.usable(it) }
        return Plan(changes, unchanged, skipped, validMacros?.takeIf { it != currentMacros })
    }

    private fun wholeNumber(raw: Any): Int? = when (raw) {
        is Int -> raw
        is Long -> if (raw in Int.MIN_VALUE..Int.MAX_VALUE) raw.toInt() else null
        is Double -> if (raw == Math.floor(raw) && Math.abs(raw) < 1e9) raw.toInt() else null
        else -> null
    }

    /**
     * Stores what a [plan] found. Import and a profile pushed by the host both end here, so
     * a setting changes the same way whichever brought it. [remove] lists keys to put back to
     * their default. [macros] stores the macro pad when the plan replaces it.
     */
    fun write(
        prefs: SharedPreferences,
        plan: Plan,
        remove: Collection<String> = emptyList(),
        macros: (List<MacroButton>) -> Unit
    ) {
        if (plan.changes.isNotEmpty() || remove.isNotEmpty()) {
            val editor = prefs.edit()
            for ((key, value) in plan.changes) {
                when (value) {
                    is Boolean -> editor.putBoolean(key, value)
                    is Int -> editor.putInt(key, value)
                    is String -> editor.putString(key, value)
                }
            }
            for (key in remove) editor.remove(key)
            editor.apply()
        }
        plan.macros?.let(macros)
    }

    // endregion

    // region JSON

    /**
     * [device] is left out when null (a synced profile names no tablet). [indent] of 0 writes
     * one line.
     */
    fun toJson(
        settings: Map<String, Any>,
        macros: List<MacroButton>,
        device: String?,
        indent: Int = 2
    ): String {
        val values = JSONObject()
        for ((key, value) in settings) values.put(key, value)
        // Every field of a button, the ones this app does not know included.
        val pad = JSONArray(MacroPadFormat.write(macros))
        val root = JSONObject()
            .put("format", FORMAT)
            .put("version", VERSION)
        if (device != null) root.put("device", device)
        root.put("settings", values).put("macros", pad)
        return if (indent > 0) root.toString(indent) else root.toString()
    }

    /** Reads a profile, or throws [InvalidProfile] saying why the text is not one. */
    fun parse(text: String): Profile {
        try {
            val root = JSONObject(text)
            if (root.optString("format") != FORMAT) throw InvalidProfile("format")
            val version = root.optInt("version", 0)
            if (version < 1 || version > VERSION) throw InvalidProfile("version")
            val values = root.optJSONObject("settings") ?: throw InvalidProfile("settings")
            val settings = LinkedHashMap<String, Any>()
            for (key in values.keys()) {
                val value = values.get(key)
                if (value is Boolean || value is Number || value is String) settings[key] = value
            }
            // An array of buttons, or the object that wraps one; anything else leaves the pad alone.
            val pad = root.opt("macros")
            val macros = if (pad is JSONArray || pad is JSONObject) MacroPadFormat.parse(pad.toString()) else null
            return Profile(settings, macros, root.optString("device"))
        } catch (e: JSONException) {
            throw InvalidProfile("json")
        }
    }

    // endregion
}
