package com.supermarsx.uberdisplay.feedback

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * The key click sounds, made here from sine tones and noise: no recorded samples. Each sound
 * is a few decaying tones plus a noise burst (the strike); the same input always gives the
 * same samples.
 */
object KeySoundSynth {
    const val SAMPLE_RATE = 44100

    /** One decaying sine. [decayMs] is the time to fall to about a third. */
    data class Tone(val hz: Float, val gain: Float, val decayMs: Float)

    data class Params(
        val durationMs: Int,
        val tones: List<Tone>,
        /** The strike: white noise, smoothed by [noiseSmooth] (0 is raw, towards 1 is duller). */
        val noiseGain: Float,
        val noiseDecayMs: Float,
        val noiseSmooth: Float,
        /** A second, quieter strike this long after the first; 0 for none. */
        val echoMs: Float = 0f,
        val echoGain: Float = 0f,
        /** The loudest sample, 0 to 1. */
        val peak: Float = 0.8f
    )

    private fun base(kind: SoundKind): Params = when (kind) {
        // A dull thump: low tones, hardly any strike.
        SoundKind.SOFT -> Params(
            durationMs = 45,
            tones = listOf(Tone(190f, 1f, 9f), Tone(380f, 0.3f, 5f)),
            noiseGain = 0.15f, noiseDecayMs = 3f, noiseSmooth = 0.85f,
            peak = 0.7f
        )
        // A sharp click with a short plastic ring, and the bottom-out just after.
        SoundKind.MECHANICAL -> Params(
            durationMs = 55,
            tones = listOf(Tone(2300f, 0.55f, 4f), Tone(520f, 0.5f, 8f), Tone(4100f, 0.2f, 2.5f)),
            noiseGain = 0.9f, noiseDecayMs = 1.8f, noiseSmooth = 0.2f,
            echoMs = 7f, echoGain = 0.45f,
            peak = 0.85f
        )
        // A hard strike with a longer metallic ring.
        SoundKind.TYPEWRITER -> Params(
            durationMs = 95,
            tones = listOf(Tone(1150f, 0.6f, 14f), Tone(3350f, 0.35f, 18f), Tone(260f, 0.5f, 7f)),
            noiseGain = 1f, noiseDecayMs = 3.5f, noiseSmooth = 0.35f,
            echoMs = 13f, echoGain = 0.3f,
            peak = 0.9f
        )
    }

    /** The sound for one kind of key: modifiers a little higher, large keys lower and longer. */
    fun params(kind: SoundKind, variant: SoundVariant): Params {
        val p = base(kind)
        return when (variant) {
            SoundVariant.KEY -> p
            SoundVariant.MODIFIER -> p.copy(tones = p.tones.map { it.copy(hz = it.hz * 1.18f) }, peak = p.peak * 0.9f)
            SoundVariant.LARGE -> p.copy(
                durationMs = (p.durationMs * 1.35f).roundToInt(),
                tones = p.tones.map { it.copy(hz = it.hz * 0.7f, decayMs = it.decayMs * 1.4f) }
            )
            SoundVariant.RELEASE -> p.copy(
                durationMs = (p.durationMs * 0.6f).roundToInt(),
                tones = p.tones.map { it.copy(hz = it.hz * 1.45f, decayMs = it.decayMs * 0.6f) },
                echoMs = 0f, echoGain = 0f,
                peak = p.peak * 0.55f
            )
        }
    }

    /** Mono 16-bit samples, scaled so the loudest is [Params.peak] of full scale. */
    fun render(params: Params, sampleRate: Int = SAMPLE_RATE): ShortArray {
        val count = (params.durationMs * sampleRate / 1000).coerceAtLeast(1)
        val mix = FloatArray(count)
        addStrike(mix, params, sampleRate, 0, 1f)
        if (params.echoMs > 0f && params.echoGain > 0f) {
            addStrike(mix, params, sampleRate, (params.echoMs * sampleRate / 1000f).roundToInt(), params.echoGain)
        }
        // Fade the last fifth to nothing so the sound ends without a tick of its own.
        val fadeFrom = count * 4 / 5
        for (i in fadeFrom until count) mix[i] *= (count - 1 - i).toFloat() / (count - fadeFrom)
        val loudest = mix.maxOf { abs(it) }
        val scale = if (loudest > 0f) params.peak.coerceIn(0f, 1f) * Short.MAX_VALUE / loudest else 0f
        return ShortArray(count) { (mix[it] * scale).roundToInt().toShort() }
    }

    private fun addStrike(mix: FloatArray, params: Params, sampleRate: Int, start: Int, gain: Float) {
        // A fixed seed: the noise is the same every time.
        var seed = 0x2545F491
        var smooth = 0f
        for (i in start until mix.size) {
            val t = (i - start).toFloat() / sampleRate
            val ms = t * 1000f
            var sample = 0f
            for (tone in params.tones) {
                sample += tone.gain * exp(-ms / tone.decayMs) * sin(2.0 * PI * tone.hz * t).toFloat()
            }
            seed = seed * 1664525 + 1013904223
            val white = (seed ushr 8) / 8388608f - 1f
            smooth = smooth * params.noiseSmooth + white * (1f - params.noiseSmooth)
            sample += params.noiseGain * exp(-ms / params.noiseDecayMs) * smooth
            mix[i] += sample * gain
        }
    }

    /** [samples] as a complete WAV file: mono, 16-bit PCM. */
    fun wav(samples: ShortArray, sampleRate: Int = SAMPLE_RATE): ByteArray {
        val dataSize = samples.size * 2
        val out = ByteArray(44 + dataSize)
        var at = 0
        fun text(value: String) {
            for (c in value) out[at++] = c.code.toByte()
        }
        fun int32(value: Int) {
            for (shift in 0..24 step 8) out[at++] = (value shr shift).toByte()
        }
        fun int16(value: Int) {
            out[at++] = value.toByte()
            out[at++] = (value shr 8).toByte()
        }
        text("RIFF"); int32(36 + dataSize); text("WAVE")
        text("fmt "); int32(16); int16(1); int16(1)
        int32(sampleRate); int32(sampleRate * 2); int16(2); int16(16)
        text("data"); int32(dataSize)
        for (s in samples) int16(s.toInt())
        return out
    }
}
