package com.supermarsx.uberdisplay.input

/**
 * The keys of the on-screen keyboard that are down on the PC, by the finger (pointer id)
 * holding each, and the latched (sticky) modifiers. Pure, so it can be tested without a view.
 *
 * The rule it keeps: every key-down it sends is followed by exactly one key-up, whatever
 * happens to the finger. A key belongs to the finger that landed on it until that finger
 * lifts: sliding off onto another key changes nothing, a second finger has its own key, and a
 * finger lifting releases only its own. A cancelled gesture, a finger id that lands again
 * without having lifted, and a new gesture that starts while keys of an earlier one are still
 * held (their lift was lost) all release those keys first. Latched modifiers are kept down on
 * the PC until the next key press uses them, or until [releaseAll].
 *
 * [K] is the view's key object; it is only kept and handed back.
 */
class KeyPresses<K : Any>(private val out: Out) {
    interface Out {
        /** Sends a key-down or key-up to the PC. */
        fun key(code: Int, down: Boolean)

        /** Starts repeating [code] after the repeat delay; 0 stops any repeat. */
        fun repeat(code: Int)
    }

    enum class Kind {
        /** Shift, Ctrl, Alt, Win: held while the finger rests, latched by a tap. */
        MODIFIER,

        /** A key that types (sent by position, or as a character): it uses up latched modifiers. */
        KEY,

        /** Held without sending anything and without using latched modifiers (the language key). */
        PASSIVE
    }

    class Entry<K>(val key: K, val code: Int, val kind: Kind) {
        /** A modifier that was held while another key went down: it does not latch on lifting. */
        var usedAsChord = false

        /** Space with "Swipe on Space": sent when the finger lifts unless it swiped. */
        var deferred = false
        var startX = 0f
        val modifier: Boolean get() = kind == Kind.MODIFIER
    }

    /** Taps on a modifier latch it for the next key press. */
    var sticky = true

    private val held = LinkedHashMap<Int, Entry<K>>()
    private val latched = LinkedHashMap<Int, K>()
    private var repeatOwner: Int? = null

    fun entry(pointer: Int): Entry<K>? = held[pointer]

    fun entries(): Collection<Entry<K>> = held.values

    fun latchedCodes(): Set<Int> = latched.keys

    fun isLatched(code: Int): Boolean = latched.containsKey(code)

    /** True while a finger holds a key that sent [code]. */
    fun holdsCode(code: Int): Boolean = held.values.any { it.code == code && code != 0 }

    /** Everything that is down on the PC: held keys, then latched modifiers, each once. */
    fun downOnPc(): List<Int> = KeyOutput.releaseOrder(held.values.map { it.code }, latched.keys)

    /**
     * The first finger of a new gesture lands. Keys still held from an earlier gesture lost
     * their lift (the view missed the up or the cancel): they are released now.
     */
    fun gestureStarted() {
        if (held.isNotEmpty()) cancel()
    }

    /** A finger lands on a modifier. A latched modifier is let go by a second tap. */
    fun pressModifier(pointer: Int, key: K, code: Int) {
        dropStale(pointer)
        if (latched.remove(code) != null) {
            out.key(code, false)
            held[pointer] = Entry(key, 0, Kind.MODIFIER)
        } else {
            out.key(code, true)
            held[pointer] = Entry(key, code, Kind.MODIFIER)
        }
    }

    /** A finger lands on a key sent by position: down now, repeating while held when [repeat]. */
    fun pressKey(pointer: Int, key: K, code: Int, repeat: Boolean) {
        dropStale(pointer)
        chord()
        stopRepeat()
        out.key(code, true)
        held[pointer] = Entry(key, code, Kind.KEY)
        if (repeat) {
            repeatOwner = pointer
            out.repeat(code)
        }
    }

    /**
     * A finger lands on a key whose character was sent as text: nothing is held on the PC, the
     * caller repeats the text itself; its repeat ends when this finger lifts.
     */
    fun pressTyped(pointer: Int, key: K) {
        dropStale(pointer)
        chord()
        stopRepeat()
        held[pointer] = Entry(key, 0, Kind.KEY)
        repeatOwner = pointer
    }

    /** A finger rests on a key that sends nothing yet: the language key, or a deferred Space. */
    fun hold(pointer: Int, key: K, kind: Kind = Kind.PASSIVE): Entry<K> {
        dropStale(pointer)
        return Entry(key, 0, kind).also { held[pointer] = it }
    }

    /** Another key goes down while modifiers are held: they become part of a chord. */
    fun chord() {
        for (entry in held.values) if (entry.modifier) entry.usedAsChord = true
    }

    /**
     * A finger lifts. A key is released (and its repeat stopped) and uses up the latched
     * modifiers; a modifier tapped on its own latches, a held one is released. Returns what the
     * finger held, or null.
     */
    fun lift(pointer: Int): Entry<K>? {
        val entry = held.remove(pointer) ?: return null
        if (repeatOwner == pointer) stopRepeat()
        when (entry.kind) {
            Kind.MODIFIER -> if (entry.code != 0) {
                if (sticky && !entry.usedAsChord) {
                    latched[entry.code] = entry.key
                } else if (!holdsCode(entry.code)) {
                    out.key(entry.code, false)
                }
            }
            Kind.KEY -> {
                // Two fingers on one key: it goes up with the last of them.
                if (entry.code != 0 && !holdsCode(entry.code)) out.key(entry.code, false)
                // A latched modifier applies to exactly one key press.
                releaseLatched()
            }
            Kind.PASSIVE -> Unit
        }
        return entry
    }

    /** Forgets what a finger holds without sending anything; for keys that sent nothing. */
    fun remove(pointer: Int): Entry<K>? {
        if (repeatOwner == pointer) stopRepeat()
        return held.remove(pointer)
    }

    /**
     * The gesture was cancelled (the system took the touch, the window lost it): every held
     * key is released and nothing latches. Latched modifiers stay latched: they were not part
     * of this touch.
     */
    fun cancel() {
        stopRepeat()
        val codes = held.values.map { it.code }.filter { it != 0 }.distinct()
        held.clear()
        for (code in codes) out.key(code, false)
    }

    /** Lets go of the latched modifiers. */
    fun releaseLatched() {
        if (latched.isEmpty()) return
        val codes = latched.keys.toList()
        latched.clear()
        for (code in codes) out.key(code, false)
    }

    /** Lets go of everything: held keys, then latched modifiers. */
    fun releaseAll() {
        stopRepeat()
        val codes = downOnPc()
        held.clear()
        latched.clear()
        for (code in codes) out.key(code, false)
    }

    private fun stopRepeat() {
        if (repeatOwner == null) return
        repeatOwner = null
        out.repeat(0)
    }

    /** The same finger id lands again without having lifted: its old key is released first. */
    private fun dropStale(pointer: Int) {
        val stale = held.remove(pointer) ?: return
        if (repeatOwner == pointer) stopRepeat()
        if (stale.code != 0 && !holdsCode(stale.code)) out.key(stale.code, false)
    }
}
