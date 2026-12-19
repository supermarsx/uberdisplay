package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.feedback.KeySoundSynth
import com.supermarsx.uberdisplay.feedback.SoundKind
import com.supermarsx.uberdisplay.feedback.SoundVariant
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

class KeySoundSynthTest {
    private fun all() = SoundKind.values().flatMap { kind -> SoundVariant.values().map { kind to it } }

    private fun peak(samples: ShortArray) = samples.maxOf { abs(it.toInt()) }

    @Test
    fun everySoundIsShortAndHasSomethingInIt() {
        for ((kind, variant) in all()) {
            val p = KeySoundSynth.params(kind, variant)
            val name = "$kind $variant"
            assertTrue(name, p.durationMs in 15..150)
            assertTrue(name, p.tones.isNotEmpty())
            assertTrue(name, p.tones.all { it.hz > 60f && it.hz < KeySoundSynth.SAMPLE_RATE / 2 && it.decayMs > 0f })
            assertTrue(name, p.peak > 0f && p.peak <= 1f)
            assertTrue(name, p.noiseDecayMs > 0f && p.noiseSmooth >= 0f && p.noiseSmooth < 1f)
            assertTrue(name, p.echoMs < p.durationMs)
        }
    }

    @Test
    fun renderedLengthMatchesTheDurationAndThePeakMatchesTheParameter() {
        for ((kind, variant) in all()) {
            val p = KeySoundSynth.params(kind, variant)
            val samples = KeySoundSynth.render(p)
            assertEquals(p.durationMs * KeySoundSynth.SAMPLE_RATE / 1000, samples.size)
            // Scaled to the peak, so never clipped.
            assertEquals((p.peak * Short.MAX_VALUE).toDouble(), peak(samples).toDouble(), 2.0)
        }
    }

    @Test
    fun theSoundStartsAtTheStrikeAndFadesToSilence() {
        for ((kind, variant) in all()) {
            val samples = KeySoundSynth.render(KeySoundSynth.params(kind, variant))
            val tenth = samples.size / 10
            val head = peak(samples.copyOfRange(0, tenth * 3))
            val tail = peak(samples.copyOfRange(samples.size - tenth, samples.size))
            assertTrue("$kind $variant", tail < head / 10)
            assertEquals(0, samples.last().toInt())
        }
    }

    @Test
    fun theSameInputGivesTheSameSamples() {
        val p = KeySoundSynth.params(SoundKind.MECHANICAL, SoundVariant.KEY)
        assertArrayEquals(KeySoundSynth.render(p), KeySoundSynth.render(p))
    }

    @Test
    fun theThreeSoundsDiffer() {
        val rendered = SoundKind.values().map { KeySoundSynth.render(KeySoundSynth.params(it, SoundVariant.KEY)).toList() }
        assertEquals(3, rendered.toSet().size)
        // The typewriter rings longest, the soft sound is the dullest.
        fun duration(kind: SoundKind) = KeySoundSynth.params(kind, SoundVariant.KEY).durationMs
        assertTrue(duration(SoundKind.TYPEWRITER) > duration(SoundKind.MECHANICAL))
        fun top(kind: SoundKind) = KeySoundSynth.params(kind, SoundVariant.KEY).tones.maxOf { it.hz }
        assertTrue(top(SoundKind.SOFT) < top(SoundKind.TYPEWRITER))
        assertTrue(top(SoundKind.SOFT) < top(SoundKind.MECHANICAL))
    }

    @Test
    fun variantsShiftThePitchLengthAndLoudness() {
        for (kind in SoundKind.values()) {
            val key = KeySoundSynth.params(kind, SoundVariant.KEY)
            val modifier = KeySoundSynth.params(kind, SoundVariant.MODIFIER)
            val large = KeySoundSynth.params(kind, SoundVariant.LARGE)
            val release = KeySoundSynth.params(kind, SoundVariant.RELEASE)
            assertTrue(modifier.tones[0].hz > key.tones[0].hz)
            assertTrue(large.tones[0].hz < key.tones[0].hz)
            assertTrue(large.durationMs > key.durationMs)
            assertTrue(release.tones[0].hz > key.tones[0].hz)
            assertTrue(release.durationMs < key.durationMs)
            assertTrue(release.peak < key.peak)
            assertEquals(0f, release.echoGain, 0f)
        }
    }

    @Test
    fun renderFollowsTheSampleRate() {
        val p = KeySoundSynth.params(SoundKind.SOFT, SoundVariant.KEY)
        assertEquals(p.durationMs * 8, KeySoundSynth.render(p, 8000).size)
    }

    @Test
    fun wavIsMono16BitPcmWithTheSamplesLittleEndian() {
        val samples = shortArrayOf(0, 1, -1, 0x1234, Short.MIN_VALUE)
        val wav = KeySoundSynth.wav(samples, 44100)
        assertEquals(44 + samples.size * 2, wav.size)
        fun text(at: Int) = String(wav, at, 4, Charsets.US_ASCII)
        fun int32(at: Int) = (0..3).fold(0) { acc, i -> acc or ((wav[at + i].toInt() and 0xFF) shl (8 * i)) }
        fun int16(at: Int) = (wav[at].toInt() and 0xFF) or ((wav[at + 1].toInt() and 0xFF) shl 8)
        assertEquals("RIFF", text(0))
        assertEquals(wav.size - 8, int32(4))
        assertEquals("WAVE", text(8))
        assertEquals("fmt ", text(12))
        assertEquals(16, int32(16))
        assertEquals(1, int16(20))
        assertEquals(1, int16(22))
        assertEquals(44100, int32(24))
        assertEquals(88200, int32(28))
        assertEquals(2, int16(32))
        assertEquals(16, int16(34))
        assertEquals("data", text(36))
        assertEquals(samples.size * 2, int32(40))
        assertEquals(0x34, wav[44 + 6].toInt())
        assertEquals(0x12, wav[44 + 7].toInt())
        assertEquals(0x8000, int16(44 + 8))
        assertFalse(wav.copyOfRange(44, wav.size).all { it == 0.toByte() })
    }
}
