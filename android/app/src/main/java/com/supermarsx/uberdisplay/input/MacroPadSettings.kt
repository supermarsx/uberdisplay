package com.supermarsx.uberdisplay.input

import android.content.SharedPreferences

/**
 * The Macro pad settings (Settings, Input, "Macro pad"), read once per change. The keys and
 * defaults are those of `res/xml/prefs_input.xml`.
 */
data class MacroPadSettings(
    /** Cells across; 0 follows from [tileDp]. */
    val columns: Int = 0,
    /** Cells down one screen; 0 follows from the cell width. */
    val rows: Int = 0,
    /** The tile width aimed at while [columns] is 0. */
    val tileDp: Float = 152f,
    val gapDp: Float = 8f,
    val radiusDp: Float = 6f,
    /** 1 is the usual label size. */
    val labelScale: Float = 1f,
    val iconScale: Float = 1f,
    val showLabels: Boolean = true,
    val showIcons: Boolean = true,
    val style: String = STYLE_STRIPE,
    /** The second line of a tile: what it does. */
    val showSub: Boolean = true,
    /** The small mark in a tile's corner: key, text, script, program, link, PC. */
    val showBadges: Boolean = true,
    val paged: Boolean = false,
    val pageDots: Boolean = true,
    /** No editing from the pad until it is switched off in Settings. */
    val locked: Boolean = false,
    val longPress: String = LONG_NONE,
    val repeatDelayMs: Long = 420,
    val repeatIntervalMs: Long = 120,
    /** Vibration and sound on a press, as the Keyboard feedback settings say. */
    val feedback: Boolean = true,
    /** The pressed look: the tile shrinks a little and lights up. */
    val pressVisual: Boolean = true,
    /** The ring on a tile that waits for the PC, and the cooldown after "busy". */
    val progress: Boolean = true,
    /** The tick or the red state when the PC has answered. */
    val resultVisual: Boolean = true,
    /** Vibration and sound when the PC has answered. */
    val resultCue: Boolean = true,
    /** How long a failure stays on the tile and in the banner; 0 shows no banner. */
    val bannerSeconds: Int = 4
) {
    companion object {
        const val KEY_COLUMNS = "macro_columns"
        const val KEY_ROWS = "macro_rows"
        const val KEY_SIZE = "macro_size"
        const val KEY_GAP = "macro_tile_gap"
        const val KEY_RADIUS = "macro_radius"
        const val KEY_LABEL_SCALE = "macro_label_scale"
        const val KEY_ICON_SCALE = "macro_icon_scale"
        const val KEY_SHOW_LABELS = "macro_show_labels"
        const val KEY_SHOW_ICONS = "macro_show_icons"
        const val KEY_STYLE = "macro_style"
        const val KEY_OVERFLOW = "macro_overflow"
        const val KEY_PAGE_DOTS = "macro_page_dots"
        const val KEY_LOCK = "macro_lock"
        const val KEY_LONG_PRESS = "macro_long_press"
        const val KEY_REPEAT_DELAY = "macro_repeat_delay"
        const val KEY_REPEAT_INTERVAL = "macro_repeat_interval"
        const val KEY_FEEDBACK = "macro_feedback"

        const val KEY_SHOW_SUB = "macro_show_sub"
        const val KEY_SHOW_BADGES = "macro_show_badges"
        const val KEY_PRESS_VISUAL = "macro_fb_press"
        const val KEY_PROGRESS = "macro_fb_progress"
        const val KEY_RESULT_VISUAL = "macro_fb_result"
        const val KEY_RESULT_CUE = "macro_fb_result_cue"
        const val KEY_BANNER = "macro_banner_seconds"

        const val STYLE_STRIPE = "stripe"
        const val STYLE_TINTED = "tinted"
        const val STYLE_FILLED = "filled"
        const val STYLE_OUTLINED = "outlined"
        const val STYLE_GLASS = "glass"

        const val LONG_NONE = "none"
        const val LONG_EDIT = "edit"
        const val LONG_REPEAT = "repeat"

        /** The tile width, in dp, each "Button size" stands for. */
        fun tileDp(size: String?): Float = when (size) {
            "tiny" -> 80f
            "small" -> 112f
            "large" -> 208f
            "huge" -> 272f
            else -> 152f
        }

        fun read(prefs: SharedPreferences): MacroPadSettings {
            // A value of the wrong type (a hand-edited import) counts as the default.
            fun int(key: String, default: Int): Int = try {
                prefs.getInt(key, default)
            } catch (_: ClassCastException) {
                default
            }
            fun text(key: String, default: String): String = try {
                prefs.getString(key, default) ?: default
            } catch (_: ClassCastException) {
                default
            }
            fun flag(key: String, default: Boolean): Boolean = try {
                prefs.getBoolean(key, default)
            } catch (_: ClassCastException) {
                default
            }
            return MacroPadSettings(
                columns = int(KEY_COLUMNS, 0).coerceIn(0, 12),
                rows = int(KEY_ROWS, 0).coerceIn(0, 12),
                tileDp = tileDp(text(KEY_SIZE, "medium")),
                gapDp = int(KEY_GAP, 8).coerceIn(0, 32).toFloat(),
                radiusDp = int(KEY_RADIUS, 6).coerceIn(0, 48).toFloat(),
                labelScale = int(KEY_LABEL_SCALE, 100).coerceIn(50, 200) / 100f,
                iconScale = int(KEY_ICON_SCALE, 100).coerceIn(50, 200) / 100f,
                showLabels = flag(KEY_SHOW_LABELS, true),
                showIcons = flag(KEY_SHOW_ICONS, true),
                style = text(KEY_STYLE, STYLE_STRIPE),
                showSub = flag(KEY_SHOW_SUB, true),
                showBadges = flag(KEY_SHOW_BADGES, true),
                paged = text(KEY_OVERFLOW, "scroll") == "paged",
                pageDots = flag(KEY_PAGE_DOTS, true),
                locked = flag(KEY_LOCK, false),
                longPress = text(KEY_LONG_PRESS, LONG_NONE),
                repeatDelayMs = int(KEY_REPEAT_DELAY, 420).coerceIn(100, 2000).toLong(),
                repeatIntervalMs = int(KEY_REPEAT_INTERVAL, 120).coerceIn(20, 2000).toLong(),
                feedback = flag(KEY_FEEDBACK, true),
                pressVisual = flag(KEY_PRESS_VISUAL, true),
                progress = flag(KEY_PROGRESS, true),
                resultVisual = flag(KEY_RESULT_VISUAL, true),
                resultCue = flag(KEY_RESULT_CUE, true),
                bannerSeconds = int(KEY_BANNER, 4).coerceIn(0, 15)
            )
        }
    }
}
