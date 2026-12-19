package com.supermarsx.uberdisplay.media

/**
 * What happens to each picture the decoder produces. A display stream wants the newest
 * picture on the glass and nothing waiting behind it, at any frame rate:
 *
 * - a picture is shown the moment it exists, with "now" as its render time, so it goes out
 *   at the next refresh of the panel and is never held for a later one;
 * - when several pictures are ready at once (the thread was late, or the stream is faster
 *   than this loop) only the newest is shown and the older ones are dropped unseen;
 * - nothing is kept between passes, so no queue can build up and add delay.
 *
 * Knows nothing of Android: [Output] stands for the codec, and time is passed in.
 */
class FrameReleasePolicy(private val maxBatch: Int = MAX_BATCH) {
    /** The decoder's output side, as much of it as the policy needs. */
    interface Output {
        /**
         * The next decoded picture, waiting up to [waitUs] for one (0 does not wait);
         * [NONE] when there is none.
         */
        fun next(waitUs: Long): Int

        /** True when the picture [next] returned last marks the end of the stream. */
        fun endOfStream(): Boolean

        /** Gives [index] back to the decoder without showing it. */
        fun drop(index: Int)

        /** Gives [index] to the screen, to be shown at the first refresh at or after [renderTimeNs]. */
        fun show(index: Int, renderTimeNs: Long)
    }

    /** What one pass did. [decoded] = [skipped] + 1 whenever a picture was taken. */
    data class Pass(val decoded: Int, val skipped: Int, val shown: Boolean)

    /**
     * One pass: waits up to [waitUs] for a picture, takes every further picture that is
     * already there, drops all but the newest and shows that one. [nowNs] is read right
     * before the picture is handed over.
     */
    fun drain(output: Output, waitUs: Long, nowNs: () -> Long): Pass {
        var latest = output.next(waitUs)
        if (latest < 0) return NOTHING
        var endOfStream = output.endOfStream()
        var decoded = 1
        var skipped = 0
        // Bounded so a decoder that always has one more cannot keep the screen waiting.
        while (decoded < maxBatch) {
            val newer = output.next(0)
            if (newer < 0) break
            output.drop(latest)
            skipped++
            decoded++
            latest = newer
            endOfStream = output.endOfStream()
        }
        if (endOfStream) {
            output.drop(latest)
            return Pass(decoded, skipped, shown = false)
        }
        output.show(latest, renderTimeNs(nowNs()))
        return Pass(decoded, skipped, shown = true)
    }

    /**
     * The render time for a picture handed over at [nowNs]: now. The screen then takes it at
     * its next refresh, whatever the refresh rate, and when two pictures land in the same
     * refresh interval the later one replaces the earlier instead of queueing behind it.
     */
    fun renderTimeNs(nowNs: Long): Long = nowNs

    companion object {
        const val NONE = -1
        const val MAX_BATCH = 64
        private val NOTHING = Pass(0, 0, shown = false)
    }
}
