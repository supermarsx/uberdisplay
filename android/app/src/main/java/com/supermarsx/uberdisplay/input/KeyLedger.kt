package com.supermarsx.uberdisplay.input

/**
 * Every key this device has pressed on the PC and not let go yet. Pure, so it can be tested;
 * [RemoteKeys] keeps the one that counts.
 *
 * The PC holds a key once, however often it went down (auto-repeat sends the press again), so
 * the ledger does too: a release lets go of the key, and a release of a key that is not held is
 * not sent at all (it would mean nothing to the PC, and an old host would inject it).
 */
class KeyLedger {
    private val held = LinkedHashSet<Int>()

    /** A key-down (or a repeat of one). Always sent. */
    @Synchronized
    fun down(code: Int) {
        held.add(code)
    }

    /** A key-up: true when the key was held, so the release has to be sent. */
    @Synchronized
    fun up(code: Int): Boolean = held.remove(code)

    @Synchronized
    fun isHeld(code: Int): Boolean = held.contains(code)

    /** The keys held, oldest first. */
    @Synchronized
    fun held(): List<Int> = held.toList()

    /** Forgets every key and returns them in the order to release them: modifiers last. */
    @Synchronized
    fun takeAll(): List<Int> {
        val keys = held.filter { it !in MODIFIERS } + held.filter { it in MODIFIERS }
        held.clear()
        return keys
    }

    companion object {
        /** Android's Shift, Alt, Ctrl and Meta (Win, Command) keycodes, left and right. */
        val MODIFIERS = setOf(59, 60, 57, 58, 113, 114, 117, 118)
    }
}
