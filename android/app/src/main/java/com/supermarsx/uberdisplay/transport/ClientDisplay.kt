package com.supermarsx.uberdisplay.transport

/**
 * The refresh rate of the display the session is shown on, as last observed by the UI. The
 * listener thread reads it when it tells the host what this tablet can do.
 */
object ClientDisplay {
    /** Whole Hz, or 0 while nothing has been observed. */
    @Volatile
    var refreshHz: Int = 0
        private set

    /** Called with the new rate when it changes, on the thread that observed it. */
    @Volatile
    var onRefreshChanged: ((Int) -> Unit)? = null

    fun update(refreshRate: Float) {
        val hz = roundHz(refreshRate)
        if (hz == 0 || hz == refreshHz) return
        refreshHz = hz
        onRefreshChanged?.invoke(hz)
    }

    /** 59.94 reads as 60 and 119.88 as 120; anything unusable as 0. */
    fun roundHz(refreshRate: Float): Int {
        if (refreshRate.isNaN() || refreshRate < 1f) return 0
        return Math.round(refreshRate).coerceIn(1, 0xFFFF)
    }
}
