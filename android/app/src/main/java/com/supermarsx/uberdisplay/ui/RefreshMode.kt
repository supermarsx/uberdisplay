package com.supermarsx.uberdisplay.ui

import com.supermarsx.uberdisplay.power.BatteryPolicy

/**
 * The Display setting "Refresh rate": automatic (the display's fastest rate) or one of the
 * rates the display really has at its current resolution. Worked out from plain values so it
 * can be tested without a device; nothing here knows an upper limit for a rate.
 */
object RefreshMode {
    /** Stores [AUTO] or a whole number of Hz ("60", "144", "240"). */
    const val KEY = "display_refresh"
    const val AUTO = "auto"

    /** The switch this setting replaced: true asked for the fastest rate, false did not. */
    const val LEGACY_KEY = "display_hfr"

    /** What the old switch in its off position becomes. */
    const val LEGACY_OFF_HZ = 60

    /** 59.94 reads as 60 and 239.76 as 240; anything unusable as 0. */
    fun wholeHz(rate: Float): Int = if (rate.isNaN() || rate < 1f) 0 else Math.round(rate)

    /** The distinct whole rates in [available], slowest first. */
    fun rates(available: List<Float>): List<Int> =
        available.map { wholeHz(it) }.filter { it > 0 }.distinct().sorted()

    /** The stored values to offer: [AUTO], then every rate, slowest first. */
    fun values(available: List<Float>): List<String> = listOf(AUTO) + rates(available).map { it.toString() }

    /** The rate a stored value asks for, or null for automatic (also for anything unreadable). */
    fun chosenHz(choice: String?): Int? = choice?.trim()?.toIntOrNull()?.takeIf { it > 0 }

    /** True when [choice] names a rate that [available] does not have. */
    fun missing(available: List<Float>, choice: String?): Boolean {
        val hz = chosenHz(choice) ?: return false
        return hz !in rates(available)
    }

    /**
     * The exact rate to ask the display for out of [available] (its rates at the current
     * resolution), or null when there is nothing to choose from.
     *
     * - Automatic: the fastest rate.
     * - A chosen rate: that rate; if the display does not have it, the fastest one below
     *   it, and if there is none, the slowest the display has.
     * - [capHz] (the battery saver) limits either: nothing above the cap is picked, unless
     *   every rate is above it, in which case the slowest is.
     */
    fun pick(available: List<Float>, choice: String?, capHz: Int?): Float? {
        val usable = available.filter { wholeHz(it) > 0 }
        if (usable.isEmpty()) return null
        val wanted = chosenHz(choice)
        val picked = if (wanted == null) {
            usable.maxOrNull()
        } else {
            // 59.94 and 60.0 both count as 60; the exact 60.0 wins.
            usable.filter { wholeHz(it) <= wanted }.maxOrNull() ?: usable.minOrNull()
        } ?: return null
        if (capHz != null && picked > capHz + 0.5f) {
            return BatteryPolicy.pickRefresh(usable, highRefresh = true, capHz = capHz)
        }
        return picked
    }

    /**
     * The value to store when moving on from the old switch, or null when nothing needs
     * storing: a choice was already made, or the switch was never touched (automatic is
     * the default). On became automatic; off became [LEGACY_OFF_HZ], which [pick] turns
     * into the display's slowest rate where it has no 60.
     */
    fun migrate(current: String?, legacy: Boolean?): String? {
        if (current != null || legacy == null) return null
        return if (legacy) AUTO else LEGACY_OFF_HZ.toString()
    }
}
