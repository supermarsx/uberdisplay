package com.supermarsx.uberdisplay.power

/**
 * Which battery-saving limits apply, worked out from plain values so it can be tested
 * without a device. [BatterySaver] feeds it the real battery state and applies the result.
 */
object BatteryPolicy {
    const val MODE_OFF = "off"
    const val MODE_SYSTEM = "system"
    const val MODE_BELOW = "below"
    const val MODE_ALWAYS = "always"

    /** The refresh rate the session screens ask for while saving. */
    const val SAVER_REFRESH_HZ = 60

    /** The Battery settings. */
    data class Settings(
        /** When the saver is on: [MODE_OFF], [MODE_SYSTEM], [MODE_BELOW] or [MODE_ALWAYS]. */
        val mode: String = MODE_SYSTEM,
        /** For [MODE_BELOW]: the saver is on at or below this level. */
        val belowPct: Int = 30,
        /** While saving: ask the panel for at most [SAVER_REFRESH_HZ]. */
        val capRefresh: Boolean = true,
        /** While saving: dim a session screen that has not been touched for a while. */
        val dimWhenIdle: Boolean = true,
        /** Always: keep the screen awake only while the device is charging. */
        val awakeOnlyCharging: Boolean = false,
        /** Always: stop listening after this many minutes with no PC; 0 is never. */
        val idleStopMin: Int = 0,
        /** Always: warn at or below this level while not charging; 0 is never. */
        val warnPct: Int = 15
    )

    /** The battery as the system reports it. */
    data class State(
        /** 0–100, or -1 when the device does not say. */
        val levelPct: Int,
        val charging: Boolean,
        /** The system's own battery saver is on. */
        val systemSaver: Boolean
    )

    /** What applies right now. */
    data class Limits(
        val saverActive: Boolean,
        /** The most the session screens may ask the panel for, or null for no cap. */
        val maxRefreshHz: Int?,
        val dimWhenIdle: Boolean,
        /** Whether a session screen holds the screen on. */
        val keepAwake: Boolean,
        val warn: Boolean
    )

    fun saverActive(settings: Settings, state: State): Boolean = when (settings.mode) {
        MODE_ALWAYS -> true
        MODE_SYSTEM -> state.systemSaver
        // A level that is not known never switches the saver on; charging switches it off.
        MODE_BELOW -> !state.charging && state.levelPct in 0..settings.belowPct
        else -> false
    }

    /** [keepAwakeSetting] is the Display setting "keep the screen awake". */
    fun limits(settings: Settings, state: State, keepAwakeSetting: Boolean): Limits {
        val saver = saverActive(settings, state)
        return Limits(
            saverActive = saver,
            maxRefreshHz = if (saver && settings.capRefresh) SAVER_REFRESH_HZ else null,
            dimWhenIdle = saver && settings.dimWhenIdle,
            keepAwake = keepAwakeSetting && (!settings.awakeOnlyCharging || state.charging),
            warn = settings.warnPct > 0 && !state.charging && state.levelPct in 0..settings.warnPct
        )
    }

    /** True once the listener has waited [waitedMs] with no PC and the limit is set. */
    fun idleStopDue(settings: Settings, linked: Boolean, waitedMs: Long): Boolean =
        settings.idleStopMin > 0 && !linked && waitedMs >= settings.idleStopMin * 60_000L

    /**
     * The refresh rate to ask for out of [available] (the panel's rates at the current
     * size): the fastest one, or the fastest at or under [capHz]. Null leaves the choice
     * to the system. A panel whose slowest rate is above the cap gets that slowest rate.
     */
    fun pickRefresh(available: List<Float>, highRefresh: Boolean, capHz: Int?): Float? {
        if (available.isEmpty()) return null
        if (capHz != null) {
            return available.filter { it <= capHz + 0.5f }.maxOrNull() ?: available.minOrNull()
        }
        return if (highRefresh) available.maxOrNull() else null
    }
}
