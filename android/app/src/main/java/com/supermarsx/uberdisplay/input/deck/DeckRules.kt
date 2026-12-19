package com.supermarsx.uberdisplay.input.deck

/*
 * How the keyboard and the touchpad behave together, and which keyboard size fits a frame.
 * No Android types: key codes are the plain numbers of android.view.KeyEvent.
 */

/** Picks the keyboard size for a frame (`deck_kbd_size`). */
object DeckKeyboardFit {
    /** One keyboard size: [units] key widths across, [rows] row heights tall. */
    data class Size(val name: String, val units: Float, val rows: Float)

    const val AUTO = "auto"

    /** Largest first. A function row counts as 0.78 of a row, as the keyboard draws it. */
    val SIZES = listOf(
        Size("full", 23f, 5.78f),
        Size("tkl", 18.5f, 5.78f),
        Size("75", 15f, 5.78f),
        Size("60", 15f, 5f)
    )

    /** Used when not even the 60 % board reaches the minimum key size. */
    val COMPACT = Size("phone", 12f, 5f)

    /** The smallest key, in dp, the automatic choice accepts (`deck_min_key`). */
    const val DEFAULT_MIN_KEY = 40f

    /** A key may be this much shorter than it is wide before the size counts as too small. */
    const val MIN_HEIGHT_SHARE = 0.7f

    fun fits(size: Size, width: Float, height: Float, minKey: Float): Boolean =
        width / size.units >= minKey && height / size.rows >= minKey * MIN_HEIGHT_SHARE

    /**
     * The size to show in a [width] x [height] frame (dp, the part that holds keys). A
     * [fixed] size that exists is used whatever the frame; otherwise the largest size whose
     * keys reach [minKey]: full, tenkeyless, 75 %, 60 %, and the compact board when none does.
     */
    fun pick(
        width: Float,
        height: Float,
        minKey: Float = DEFAULT_MIN_KEY,
        fixed: String? = AUTO,
        sizes: List<Size> = SIZES,
        compact: Size = COMPACT
    ): String {
        if (fixed != null && fixed != AUTO && (sizes.any { it.name == fixed } || fixed == compact.name)) return fixed
        return (sizes.firstOrNull { fits(it, width, height, minKey) } ?: compact).name
    }
}

/**
 * Typing and the pad. The rules:
 * - A new touch on the pad is ignored while a character key is down and for [windowMs]
 *   after the last key press or release: the heel of a typing hand does not move the pointer.
 * - Modifier keys (Shift, Ctrl, Alt, Win) never start that window, so Ctrl+scroll and
 *   Shift+click work at once.
 * - A touch wider than [maxContact] (dp) is ignored whenever it starts.
 * - Only the start of a touch is judged. A touch already on the pad, a drag in progress or
 *   a locked drag is never cancelled by typing.
 */
class DeckTyping(private val clock: () -> Long) {
    enum class Verdict { ACCEPT, TYPING, LARGE }

    /** Off: typing never blocks the pad. */
    var palmEnabled = true

    /** How long after a key press the pad ignores new touches, in milliseconds. */
    var windowMs = DEFAULT_WINDOW_MS

    /** Touches wider than this are ignored; 0 turns the check off. */
    var maxContact = 0f

    private val down = HashSet<Int>()
    private var lastKeyAt: Long? = null

    /** Feed every key the keyboard sends, modifiers included. */
    fun key(code: Int, isDown: Boolean) {
        if (isDown) down.add(code) else down.remove(code)
        if (!isModifier(code)) lastKeyAt = clock()
    }

    /** Everything was let go (the screen stopped or the PC went away). */
    fun reset() {
        down.clear()
        lastKeyAt = null
    }

    /** The modifier keys the PC holds for the keyboard now; they apply to pad clicks and scroll. */
    fun modifiers(): Set<Int> = down.filterTo(HashSet()) { isModifier(it) }

    /** True while the keyboard holds [code] on the PC: the pad must not send its own release. */
    fun holds(code: Int): Boolean = code in down

    /** True while a character key is down or was used within the window. */
    fun typing(now: Long = clock()): Boolean {
        if (!palmEnabled) return false
        if (down.any { !isModifier(it) }) return true
        val last = lastKeyAt ?: return false
        return now - last in 0 until windowMs
    }

    /** Judges a touch that starts on the pad now with a contact [size] (dp; 0 when unknown). */
    fun judge(size: Float, now: Long = clock()): Verdict = when {
        maxContact > 0f && size > maxContact -> Verdict.LARGE
        typing(now) -> Verdict.TYPING
        else -> Verdict.ACCEPT
    }

    fun accepts(size: Float, now: Long = clock()): Boolean = judge(size, now) == Verdict.ACCEPT

    companion object {
        const val DEFAULT_WINDOW_MS = 300L

        // android.view.KeyEvent: ALT 57/58, SHIFT 59/60, CTRL 113/114, META 117/118.
        private val MODIFIERS = setOf(57, 58, 59, 60, 113, 114, 117, 118)

        fun isModifier(code: Int): Boolean = code in MODIFIERS
    }
}

/**
 * Latched (sticky) modifiers and the pad: a latched modifier applies to exactly one key
 * press, and one finished pad click counts as that press. Moving the pointer and scrolling
 * do not use it up, so a latched Ctrl zooms with the wheel for as long as wanted.
 */
class DeckClicks {
    private var mask = 0

    /** Feed the pad's button mask; true when a click just ended and latched modifiers are used up. */
    fun buttons(next: Int): Boolean {
        val ended = mask != 0 && next == 0
        mask = next
        return ended
    }

    fun reset() {
        mask = 0
    }
}
