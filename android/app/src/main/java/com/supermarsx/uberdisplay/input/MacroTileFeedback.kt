package com.supermarsx.uberdisplay.input

/*
 * What a macro pad tile shows while it is pressed and afterwards, and the list of recent
 * presses. Decided here from events and the time, drawn by the view: no Android types, so
 * the whole press -> sent -> running -> result sequence is unit-tested.
 */

/** Where a tile is in the life of a press. */
enum class TilePhase {
    IDLE,

    /** Just sent: a short acknowledgement. */
    SENT,

    /** Sent to the PC and waiting for its answer. */
    RUNNING,
    OK,
    FAILED,

    /** The PC answered busy: a short wait before it is worth pressing again. */
    BUSY
}

/** How a press ended, for the tile and for the list of recent presses. */
enum class MacroResult {
    /** Keys, text or a local action went out; nothing answers those. */
    SENT,

    /** Sent to the PC, no answer yet. */
    WAITING,
    OK,
    FAILED,
    NOT_ALLOWED,
    UNKNOWN_ID,
    BUSY,

    /** The PC never answered. */
    NO_ANSWER,
    NOT_CONNECTED,
    NEEDS_HOST,

    /** Nothing to send: a shortcut this app cannot play, an action it does not know. */
    INVALID;

    val isFailure: Boolean get() = this == FAILED || this == NOT_ALLOWED || this == UNKNOWN_ID

    companion object {
        fun of(outcome: HostActionTracker.Outcome): MacroResult = when (outcome) {
            HostActionTracker.Outcome.OK -> OK
            HostActionTracker.Outcome.FAILED -> FAILED
            HostActionTracker.Outcome.NOT_ALLOWED -> NOT_ALLOWED
            HostActionTracker.Outcome.UNKNOWN_ID -> UNKNOWN_ID
            HostActionTracker.Outcome.BUSY -> BUSY
        }
    }
}

/**
 * The feedback state of every tile of one pad, by a key the caller chooses (one per tile).
 * Every call is given the time; [look] says what to draw at a time.
 */
class MacroTileFeedback(
    /** How long "sent" shows before the tile is idle again (or running, when an answer is due). */
    var sentMs: Long = 260,
    var okMs: Long = 900,
    /** How long a failure stays on the tile. */
    var failedMs: Long = 4000,
    /** The wait shown after the PC answered busy. */
    var busyMs: Long = 1500,
    /** A running tile shows the seconds that have passed from this long on. */
    private val elapsedAfterMs: Long = 2000,
    /** How long one hold-to-repeat pulse shows. */
    private val pulseMs: Long = 220
) {
    /** What to draw. [progress] runs 0..1 through a phase that ends by itself. */
    data class Look(
        val phase: TilePhase = TilePhase.IDLE,
        val pressed: Boolean = false,
        val progress: Float = 0f,
        /** Whole seconds a running tile has waited, once that is worth saying. */
        val elapsedSeconds: Int? = null,
        /** The PC's words for a failure, or empty. */
        val message: String = "",
        val result: MacroResult? = null,
        /** 0..1 through the pulse of the latest repeat, or null when none is showing. */
        val pulse: Float? = null,
        /** A toggle tile's state as the PC last reported it; null for a tile that is none. */
        val toggle: Boolean? = null
    )

    private class Tile {
        var pressed = false
        var phase = TilePhase.IDLE
        var since = 0L
        var awaiting = false
        var message = ""
        var result: MacroResult? = null
        var pulseAt: Long? = null
        var toggle: Boolean? = null
    }

    private val tiles = HashMap<String, Tile>()

    private fun tile(key: String) = tiles.getOrPut(key) { Tile() }

    /** A finger is on the tile. Shown at once, before anything is sent. */
    fun down(key: String) {
        tile(key).pressed = true
    }

    fun up(key: String) {
        tiles[key]?.pressed = false
    }

    /** The press went out. [awaiting]: the PC will answer it (a host action). */
    fun sent(key: String, now: Long, awaiting: Boolean) {
        val tile = tile(key)
        tile.phase = TilePhase.SENT
        tile.since = now
        tile.awaiting = awaiting
        tile.message = ""
        tile.result = if (awaiting) MacroResult.WAITING else MacroResult.SENT
    }

    /** A held tile repeated: one pulse. */
    fun repeat(key: String, now: Long) {
        val tile = tile(key)
        tile.pulseAt = now
    }

    /** The PC answered. [state] is the packet's toggle state: 1 off, 2 on, 0 not a toggle. */
    fun result(key: String, result: MacroResult, message: String, state: Int, now: Long) {
        val tile = tile(key)
        tile.phase = when {
            result == MacroResult.OK -> TilePhase.OK
            result == MacroResult.BUSY -> TilePhase.BUSY
            else -> TilePhase.FAILED
        }
        tile.since = now
        tile.awaiting = false
        tile.message = message
        tile.result = result
        when (state) {
            1 -> tile.toggle = false
            2 -> tile.toggle = true
        }
    }

    /** No answer came: the tile goes back to idle without a word. */
    fun timeout(key: String) {
        val tile = tiles[key] ?: return
        if (!tile.awaiting) return
        tile.phase = TilePhase.IDLE
        tile.awaiting = false
        tile.result = MacroResult.NO_ANSWER
    }

    /** The link is gone: nothing is held and no answer can come. Toggle states are forgotten. */
    fun linkLost() {
        for (tile in tiles.values) {
            tile.pressed = false
            tile.pulseAt = null
            tile.toggle = null
            if (tile.awaiting) {
                tile.awaiting = false
                tile.phase = TilePhase.IDLE
                tile.result = MacroResult.NO_ANSWER
            }
        }
    }

    /** A pad arrived or was edited: states of tiles that no longer exist are dropped. */
    fun keep(keys: Set<String>) {
        tiles.keys.retainAll(keys)
    }

    private fun duration(phase: TilePhase): Long = when (phase) {
        TilePhase.SENT -> sentMs
        TilePhase.OK -> okMs
        TilePhase.FAILED -> failedMs
        TilePhase.BUSY -> busyMs
        else -> 0
    }

    fun look(key: String, now: Long): Look {
        val tile = tiles[key] ?: return Look()
        var phase = tile.phase
        var since = tile.since
        // The phases that end by themselves.
        if (phase == TilePhase.SENT && now - since >= sentMs) {
            phase = if (tile.awaiting) TilePhase.RUNNING else TilePhase.IDLE
            since += sentMs
        } else if (phase != TilePhase.SENT && phase != TilePhase.RUNNING && phase != TilePhase.IDLE &&
            now - since >= duration(phase)
        ) {
            phase = TilePhase.IDLE
        }
        val length = duration(phase)
        val waited = now - tile.since
        val pulseAge = tile.pulseAt?.let { now - it }
        return Look(
            phase = phase,
            pressed = tile.pressed,
            progress = if (length > 0) ((now - since).toFloat() / length).coerceIn(0f, 1f) else 0f,
            elapsedSeconds = if (phase == TilePhase.RUNNING && waited >= elapsedAfterMs) (waited / 1000).toInt() else null,
            message = if (phase == TilePhase.FAILED || phase == TilePhase.BUSY) tile.message else "",
            result = tile.result,
            pulse = if (pulseAge != null && pulseAge in 0 until pulseMs) pulseAge.toFloat() / pulseMs else null,
            toggle = tile.toggle
        )
    }

    /** True while some tile is in a state that changes with time, so the pad must keep drawing. */
    fun animating(now: Long): Boolean = tiles.keys.any { key ->
        val look = look(key, now)
        look.phase != TilePhase.IDLE || look.pulse != null
    }

    /** The last outcome of the tile, for "tap to see what happened". */
    fun lastResult(key: String): Pair<MacroResult, String>? =
        tiles[key]?.let { tile -> tile.result?.let { it to tile.message } }
}

/** The recent presses of the macro pad, newest first, for the results list. */
class MacroHistory(private val limit: Int = 20) {
    class Entry(val id: Long, val timeMs: Long, val label: String, val result: MacroResult, val message: String)

    private val entries = ArrayList<Entry>()
    private var nextId = 1L

    /** Records a press and returns its id, for [update] when the answer comes. */
    @Synchronized
    fun add(timeMs: Long, label: String, result: MacroResult, message: String = ""): Long {
        val id = nextId++
        entries.add(0, Entry(id, timeMs, label, result, message))
        while (entries.size > limit) entries.removeAt(entries.size - 1)
        return id
    }

    /** The answer to the press recorded as [id]. Nothing happens when it has left the list. */
    @Synchronized
    fun update(id: Long, result: MacroResult, message: String = "") {
        val index = entries.indexOfFirst { it.id == id }
        if (index < 0) return
        val old = entries[index]
        entries[index] = Entry(old.id, old.timeMs, old.label, result, message)
    }

    @Synchronized
    fun list(): List<Entry> = entries.toList()

    @Synchronized
    fun clear() = entries.clear()

    companion object {
        /** One list for the Macro pad screen and the panel over the Second screen. */
        val shared = MacroHistory()
    }
}
