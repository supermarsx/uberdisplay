package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.media.DecoderTuning
import com.supermarsx.uberdisplay.media.FpsMeter
import com.supermarsx.uberdisplay.media.FrameReleasePolicy
import com.supermarsx.uberdisplay.media.KeyframeGate
import com.supermarsx.uberdisplay.media.decoderOperatingRate
import com.supermarsx.uberdisplay.media.decoderTargetRate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FrameReleasePolicyTest {
    /**
     * A decoder that turns out one picture every [periodNs] on a clock the test moves.
     * Picture n exists from n * periodNs. Showing one costs [showNs], dropping one [dropNs].
     */
    private class FakeDecoder(
        val periodNs: Long,
        val showNs: Long = 100_000L,
        val dropNs: Long = 20_000L
    ) : FrameReleasePolicy.Output {
        var nowNs = 0L
        private var taken = 0L
        var endAt = Long.MAX_VALUE
        private var lastTaken = -1L
        val shown = ArrayList<Long>()
        val shownAtNs = ArrayList<Long>()
        val renderTimes = ArrayList<Long>()
        val dropped = ArrayList<Long>()

        /** Pictures left waiting at the moment one was handed to the screen. */
        var behindAtShow = 0L

        /** Pictures decoded and not yet taken. */
        fun waiting(): Long = (nowNs / periodNs + 1 - taken).coerceAtLeast(0)

        override fun next(waitUs: Long): Int {
            if (waiting() == 0L) {
                val readyAt = taken * periodNs
                if (readyAt - nowNs > waitUs * 1_000) {
                    nowNs += waitUs * 1_000
                    return FrameReleasePolicy.NONE
                }
                nowNs = readyAt
            }
            lastTaken = taken++
            return lastTaken.toInt()
        }

        override fun endOfStream(): Boolean = lastTaken >= endAt

        override fun drop(index: Int) {
            dropped.add(index.toLong())
            nowNs += dropNs
        }

        override fun show(index: Int, renderTimeNs: Long) {
            shown.add(index.toLong())
            behindAtShow = waiting()
            shownAtNs.add(nowNs)
            renderTimes.add(renderTimeNs)
            nowNs += showNs
        }
    }

    private fun periodNs(fps: Int) = 1_000_000_000L / fps

    /** Runs passes for [seconds] of decoder time; [stallAt] maps a pass number to a pause before it. */
    private fun run(decoder: FakeDecoder, seconds: Int, stallAt: Map<Int, Long> = emptyMap()): List<FrameReleasePolicy.Pass> {
        val policy = FrameReleasePolicy()
        val passes = ArrayList<FrameReleasePolicy.Pass>()
        var n = 0
        while (decoder.nowNs < seconds * 1_000_000_000L) {
            stallAt[n]?.let { decoder.nowNs += it }
            val pass = policy.drain(decoder, 10_000) { decoder.nowNs }
            passes.add(pass)
            // Nothing is ever left waiting behind the picture just shown.
            if (pass.shown) assertEquals(0L, decoder.behindAtShow)
            n++
        }
        return passes
    }

    @Test
    fun at240FpsEveryPictureIsShownTheMomentItExists() {
        val decoder = FakeDecoder(periodNs(240))
        val passes = run(decoder, seconds = 2)
        assertEquals(0, passes.sumOf { it.skipped })
        assertTrue(decoder.dropped.isEmpty())
        assertTrue(decoder.shown.size >= 480)
        // In order, none missing, each with "now" as its render time and no waiting.
        for ((i, picture) in decoder.shown.withIndex()) {
            assertEquals(i.toLong(), picture)
            assertEquals(decoder.shownAtNs[i], decoder.renderTimes[i])
            assertEquals(picture * decoder.periodNs, decoder.shownAtNs[i])
        }
    }

    @Test
    fun at480FpsEveryPictureIsShownTheMomentItExists() {
        val decoder = FakeDecoder(periodNs(480))
        val passes = run(decoder, seconds = 2)
        assertEquals(0, passes.sumOf { it.skipped })
        assertTrue(decoder.shown.size >= 960)
        for ((i, picture) in decoder.shown.withIndex()) {
            assertEquals(i.toLong(), picture)
            assertEquals(picture * decoder.periodNs, decoder.shownAtNs[i])
        }
    }

    @Test
    fun afterAStallOnlyTheNewestPictureIsShownAndNoQueueRemains() {
        for (fps in listOf(240, 480)) {
            val period = periodNs(fps)
            val decoder = FakeDecoder(period)
            // The thread is held for 25 ms before pass 100.
            val passes = run(decoder, seconds = 1, stallAt = mapOf(100 to 25_000_000L))
            val late = passes[100]
            val behind = (25_000_000L / period).toInt()
            assertTrue("fps=$fps skipped=${late.skipped}", late.skipped in behind - 1..behind + 1)
            assertEquals(late.skipped + 1, late.decoded)
            assertTrue(late.shown)
            // What was shown after the stall was less than one frame period old.
            val index = decoder.shown.indexOfFirst { it > 100 }
            val age = decoder.shownAtNs[index] - decoder.shown[index] * period
            assertTrue("fps=$fps age=$age", age in 0 until period)
            // The stall cost those pictures and nothing more: the very next pass is on time again.
            assertEquals(late.skipped, passes.sumOf { it.skipped })
            assertEquals(0, passes[101].skipped)
            val next = decoder.shown[index + 1]
            assertEquals(decoder.shown[index] + 1, next)
            assertEquals(next * period, decoder.shownAtNs[index + 1])
            // Every picture is accounted for exactly once.
            assertEquals(passes.sumOf { it.decoded }, decoder.shown.size + decoder.dropped.size)
            assertEquals((decoder.shown + decoder.dropped).sorted(), (0 until passes.sumOf { it.decoded }).map { it.toLong() })
        }
    }

    @Test
    fun aLoopSlowerThanTheStreamShowsTheNewestEachTimeAndNeverFallsBehind() {
        // 480 pictures a second, but handing one over takes 5 ms (a slow device).
        val period = periodNs(480)
        val decoder = FakeDecoder(period, showNs = 5_000_000L)
        val passes = run(decoder, seconds = 2)
        assertTrue(passes.sumOf { it.skipped } > 0)
        for ((i, picture) in decoder.shown.withIndex()) {
            val age = decoder.shownAtNs[i] - picture * period
            // Never older than one frame period plus the time to hand back the dropped ones.
            assertTrue("age=$age", age < 2 * period)
        }
        // The delay does not grow: the last picture shown is as fresh as the first ones.
        val last = decoder.shown.lastIndex
        assertTrue(decoder.shownAtNs[last] - decoder.shown[last] * period < 2 * period)
    }

    @Test
    fun anEmptyPassAndEndOfStreamShowNothing() {
        val policy = FrameReleasePolicy()
        val idle = FakeDecoder(periodNs(1))
        idle.nowNs = 1_000_000L
        // Picture 0 is taken, then nothing for a second: the wait runs out.
        assertTrue(policy.drain(idle, 10_000) { idle.nowNs }.shown)
        val empty = policy.drain(idle, 10_000) { idle.nowNs }
        assertEquals(FrameReleasePolicy.Pass(0, 0, false), empty)

        val ending = FakeDecoder(periodNs(240))
        ending.endAt = 0
        val pass = policy.drain(ending, 10_000) { ending.nowNs }
        assertFalse(pass.shown)
        assertEquals(1, pass.decoded)
        assertEquals(listOf(0L), ending.dropped)
    }

    @Test
    fun onePassTakesABoundedNumberOfPictures() {
        // A decoder that always has another picture ready must not keep the screen waiting.
        val decoder = FakeDecoder(periodNs(480), showNs = 0, dropNs = 0)
        decoder.nowNs = 10_000_000_000L
        val pass = FrameReleasePolicy(maxBatch = 8).drain(decoder, 10_000) { decoder.nowNs }
        assertEquals(8, pass.decoded)
        assertEquals(7, pass.skipped)
        assertTrue(pass.shown)
        assertEquals(listOf(7L), decoder.shown)
    }

    @Test
    fun theFrameRateCounterReadsTrueAt240And480AndBeyond() {
        for (fps in listOf(240, 480, 960)) {
            val meter = FpsMeter()
            // Three seconds, timestamps in whole milliseconds as the decoder gives them.
            for (i in 0 until fps * 3) meter.mark(i * 1000L / fps)
            assertEquals("fps=$fps", fps.toFloat(), meter.fps(2_999), fps * 0.01f + 1f)
            assertEquals(0f, meter.fps(4_500), 0f)
        }
    }

    @Test
    fun keyframeRequestsStayRateLimitedAtFourMillisecondFrames() {
        var asked = 0
        val gate = KeyframeGate(request = { asked++ })
        gate.needKeyframe(0)
        // One second of 240 fps pictures that are not keyframes.
        var admitted = 0
        for (i in 1..240) if (gate.admit(keyframe = false, nowMs = i * 1000L / 240)) admitted++
        assertEquals(0, admitted)
        // One request at once, then one per interval: not one per skipped picture.
        assertEquals(1 + (1000 / KeyframeGate.REQUEST_INTERVAL_MS).toInt(), asked)
        assertTrue(gate.admit(keyframe = true, nowMs = 1_004))
    }

    @Test
    fun theDecoderIsToldTheStreamOrDisplayRateWithoutACeiling() {
        // Nothing measured yet: the display's rate, and never under 60.
        assertEquals(240, decoderTargetRate(0f, 240, null))
        assertEquals(60, decoderTargetRate(0f, 0, null))
        assertEquals(60, decoderTargetRate(30f, 0, null))
        // A stream faster than the display counts.
        assertEquals(480, decoderTargetRate(479.2f, 240, null))
        assertEquals(144, decoderTargetRate(60f, 144, null))
        // Not more than the decoder says it does at this size.
        assertEquals(120, decoderTargetRate(0f, 240, 120))
        assertEquals(240, decoderTargetRate(0f, 240, 960))
        // A limit that makes no sense is ignored.
        assertEquals(240, decoderTargetRate(0f, 240, 0))
        assertEquals(60, decoderTargetRate(Float.NaN, 60, null))

        assertEquals(Short.MAX_VALUE.toInt(), decoderOperatingRate(DecoderTuning.FASTEST, 240))
        assertEquals(240, decoderOperatingRate(DecoderTuning.STREAM_RATE, 240))
        assertEquals(480, decoderOperatingRate(DecoderTuning.STREAM_RATE, 480))
    }
}
