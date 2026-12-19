package com.supermarsx.uberdisplay.input

import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet

/**
 * The device's side of host actions: which presses are waiting for an answer, which buttons
 * are held and repeat, and what an answer means for the button that asked. It decides and
 * the caller sends, draws and schedules, so nothing here uses Android types or a real clock:
 * every call is given the time.
 *
 * Only the id of a button ever leaves the device, and only to a host that said it runs host
 * actions (`Capabilities` flag bit 4).
 */
class HostActionTracker(
    /** How long a press waits for its answer before it is forgotten without a word. */
    private val timeoutMs: Long = RESULT_TIMEOUT_MS,
    /** A held button's first repeat. */
    var repeatDelayMs: Long = 420,
    /** The pause between the repeats that follow. */
    var repeatIntervalMs: Long = 120
) {
    /** Whether a host action button can be pressed right now. */
    enum class Gate {
        READY,

        /** No PC is connected. */
        NOT_CONNECTED,

        /** The connected PC did not say it runs host actions. */
        NEEDS_HOST
    }

    enum class Outcome { OK, UNKNOWN_ID, NOT_ALLOWED, FAILED, BUSY }

    /** What to show on the button [id]: the answer to its press. [message] may be empty. */
    data class Flash(val id: String, val outcome: Outcome, val message: String, val state: Int)

    /** What [poll] found due. */
    sealed class Due {
        /** A held button's next repeat: send it. */
        data class Repeat(val packet: Packet.HostAction) : Due()

        /** No answer came for [id] in time. Nothing is shown for this. */
        data class TimedOut(val id: String) : Due()
    }

    private class Held(val repeat: Boolean, var nextRepeatAt: Long, val intervalMs: Long = 0)

    private val pending = LinkedHashMap<String, Long>()
    private val held = LinkedHashMap<String, Held>()

    /**
     * A button went down. Returns the packet to send, or null when nothing may be sent: the
     * [gate] is closed, the id cannot name a button, or the button is already held.
     */
    fun press(id: String, repeat: Boolean, now: Long, gate: Gate, intervalMs: Long = 0): Packet.HostAction? {
        if (gate != Gate.READY || !DeviceProtocol.isActionId(id) || held.containsKey(id)) return null
        // A button may bring its own repeat interval; 0 uses the pad's.
        held[id] = Held(repeat, now + repeatDelayMs.coerceAtLeast(MIN_REPEAT_MS), intervalMs)
        pending[id] = now + timeoutMs
        return Packet.HostAction(phase = DeviceProtocol.HOST_ACTION_PRESS, id = id)
    }

    /** The button came up. Returns the release to send, or null when no press went out. */
    fun release(id: String): Packet.HostAction? {
        held.remove(id) ?: return null
        return Packet.HostAction(phase = DeviceProtocol.HOST_ACTION_RELEASE, id = id)
    }

    /** Every held button, released: the packets to send (a screen is left, the pad is hidden). */
    fun releaseAll(): List<Packet.HostAction> = held.keys.toList().mapNotNull { release(it) }

    /**
     * The link is gone: the host has dropped whatever was held, and no answer can come.
     * Nothing is to be sent.
     */
    fun reset() {
        held.clear()
        pending.clear()
    }

    /** Repeats that are due and presses whose answer did not come. Call when [nextDue] says. */
    fun poll(now: Long): List<Due> {
        val out = ArrayList<Due>()
        for ((id, button) in held) {
            if (!button.repeat || now < button.nextRepeatAt) continue
            // One repeat per call: a late poll does not send a burst to catch up.
            val interval = if (button.intervalMs > 0) button.intervalMs else repeatIntervalMs
            button.nextRepeatAt = now + interval.coerceAtLeast(MIN_REPEAT_MS)
            pending[id] = now + timeoutMs
            out.add(Due.Repeat(Packet.HostAction(phase = DeviceProtocol.HOST_ACTION_REPEAT, id = id)))
        }
        val expired = pending.filterValues { now >= it }.keys.toList()
        for (id in expired) {
            pending.remove(id)
            out.add(Due.TimedOut(id))
        }
        return out
    }

    /** When [poll] next has something to do, or null while nothing is held or waiting. */
    fun nextDue(): Long? {
        var next: Long? = null
        for (button in held.values) if (button.repeat) next = minOf(next ?: Long.MAX_VALUE, button.nextRepeatAt)
        for (deadline in pending.values) next = minOf(next ?: Long.MAX_VALUE, deadline)
        return next
    }

    fun isPending(id: String): Boolean = pending.containsKey(id)

    fun isHeld(id: String): Boolean = held.containsKey(id)

    /**
     * The host answered. Returns what to show, or null when the answer belongs to no press
     * that is still waiting (it came too late, twice, or was never asked for) and for the
     * page switch, which has no id.
     */
    fun result(result: Packet.HostActionResult): Flash? {
        if (result.id.isEmpty()) return null
        pending.remove(result.id) ?: return null
        return Flash(result.id, outcome(result.status), result.message, result.state)
    }

    companion object {
        /**
         * A script on the PC may run for a while and the tile shows that it is running until
         * the answer comes, so the wait is long. After it the press is forgotten quietly.
         */
        const val RESULT_TIMEOUT_MS = 30_000L
        private const val MIN_REPEAT_MS = 20L

        /** [linked]: a PC is connected. [hostFlags]: its `Capabilities` flags, null until sent. */
        fun gate(linked: Boolean, hostFlags: Int?): Gate = when {
            !linked -> Gate.NOT_CONNECTED
            ((hostFlags ?: 0) and DeviceProtocol.CAP_FLAG_HOST_ACTIONS) == 0 -> Gate.NEEDS_HOST
            else -> Gate.READY
        }

        /** A status this app does not know is a failure of some kind. */
        fun outcome(status: Int): Outcome = when (status) {
            DeviceProtocol.HOST_RESULT_OK -> Outcome.OK
            DeviceProtocol.HOST_RESULT_UNKNOWN_ID -> Outcome.UNKNOWN_ID
            DeviceProtocol.HOST_RESULT_NOT_ALLOWED -> Outcome.NOT_ALLOWED
            DeviceProtocol.HOST_RESULT_BUSY -> Outcome.BUSY
            else -> Outcome.FAILED
        }
    }
}

/** Where the app meets [HostActionTracker]: the connected PC's flags, sending, and its answers. */
object HostActions {
    private val listeners = java.util.concurrent.CopyOnWriteArraySet<(Packet.HostActionResult) -> Unit>()

    fun gate(): HostActionTracker.Gate = HostActionTracker.gate(
        com.supermarsx.uberdisplay.transport.TransportStatus.tcpActive,
        com.supermarsx.uberdisplay.transport.HostSession.hostCapFlags
    )

    fun send(packet: Packet.HostAction) = com.supermarsx.uberdisplay.transport.HostLink.send(packet)

    /** [listener] is called on the session's thread for every `HostActionResult`. */
    fun addListener(listener: (Packet.HostActionResult) -> Unit) {
        listeners.add(listener)
    }

    fun removeListener(listener: (Packet.HostActionResult) -> Unit) {
        listeners.remove(listener)
    }

    fun deliver(result: Packet.HostActionResult) {
        for (listener in listeners) listener(result)
    }
}
