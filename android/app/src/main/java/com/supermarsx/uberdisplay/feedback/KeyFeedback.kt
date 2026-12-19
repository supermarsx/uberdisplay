package com.supermarsx.uberdisplay.feedback

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import android.media.AudioAttributes
import android.media.SoundPool
import android.os.Build
import android.os.SystemClock
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.provider.Settings
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.ImageButton
import androidx.preference.PreferenceManager
import java.io.File

/**
 * The one place that vibrates and clicks: the on-screen keyboard, the macro pad, the touchpad
 * click and the session controls all call [perform]. What to play is chosen by
 * [FeedbackLogic]; this object reads the settings, asks the device what it can do and plays
 * the result. Call it on the main thread.
 */
object KeyFeedback {
    const val KEY_HAPTICS = "kbd_haptics"
    const val KEY_STRENGTH = "kbd_haptic_strength"
    const val KEY_DURATION = "kbd_fb_duration"
    const val KEY_HAPTIC_DOWN = "kbd_fb_haptic_down"
    const val KEY_HAPTIC_UP = "kbd_fb_haptic_up"
    const val KEY_MODIFIERS = "kbd_fb_modifiers"
    const val KEY_SPACE_ENTER = "kbd_fb_space_enter"
    const val KEY_REPEAT_START = "kbd_fb_repeat_start"
    const val KEY_REPEAT = "kbd_fb_repeat"
    const val KEY_SYSTEM = "kbd_fb_system"
    const val KEY_TOUCHPAD_HAPTICS = "touchpad_haptics"
    const val KEY_CONTROLS = "kbd_fb_controls"
    const val KEY_SOUND = "kbd_sound"
    const val KEY_SOUND_VOLUME = "kbd_fb_sound_volume"
    const val KEY_SOUND_TYPE = "kbd_fb_sound_type"
    const val KEY_SOUND_STREAM = "kbd_fb_sound_stream"
    const val KEY_SOUND_UP = "kbd_fb_sound_up"
    const val KEY_VISUAL = "kbd_fb_visual"
    const val KEY_VISUAL_MS = "kbd_fb_visual_ms"

    private val DEFAULTS = FeedbackSettings()

    fun prefs(context: Context): SharedPreferences = PreferenceManager.getDefaultSharedPreferences(context)

    /** The feedback settings as stored; the defaults are those of prefs_input.xml. */
    fun settings(prefs: SharedPreferences): FeedbackSettings = FeedbackSettings(
        keyHaptics = prefs.getBoolean(KEY_HAPTICS, DEFAULTS.keyHaptics),
        strength = Strength.of(prefs.getString(KEY_STRENGTH, null)),
        durationMs = prefs.getInt(KEY_DURATION, DEFAULTS.durationMs),
        hapticDown = prefs.getBoolean(KEY_HAPTIC_DOWN, DEFAULTS.hapticDown),
        hapticUp = prefs.getBoolean(KEY_HAPTIC_UP, DEFAULTS.hapticUp),
        modifiers = Adjust.of(prefs.getString(KEY_MODIFIERS, null), DEFAULTS.modifiers),
        spaceEnter = Adjust.of(prefs.getString(KEY_SPACE_ENTER, null), DEFAULTS.spaceEnter),
        repeatStart = Adjust.of(prefs.getString(KEY_REPEAT_START, null), DEFAULTS.repeatStart),
        repeat = Adjust.of(prefs.getString(KEY_REPEAT, null), DEFAULTS.repeat),
        systemRule = SystemRule.of(prefs.getString(KEY_SYSTEM, null)),
        touchpadHaptics = prefs.getBoolean(KEY_TOUCHPAD_HAPTICS, DEFAULTS.touchpadHaptics),
        controlHaptics = prefs.getBoolean(KEY_CONTROLS, DEFAULTS.controlHaptics),
        sound = prefs.getBoolean(KEY_SOUND, DEFAULTS.sound),
        soundVolume = prefs.getInt(KEY_SOUND_VOLUME, DEFAULTS.soundVolume),
        soundKind = SoundKind.of(prefs.getString(KEY_SOUND_TYPE, null)),
        soundStream = SoundStream.of(prefs.getString(KEY_SOUND_STREAM, null)),
        soundUp = prefs.getBoolean(KEY_SOUND_UP, DEFAULTS.soundUp),
        visual = VisualKind.of(prefs.getString(KEY_VISUAL, null)),
        visualMs = prefs.getInt(KEY_VISUAL_MS, DEFAULTS.visualMs)
    )

    // region device

    @Volatile
    private var cachedSupport: DeviceSupport? = null

    private fun vibrator(context: Context): Vibrator? {
        val app = context.applicationContext
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            (app.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager)?.defaultVibrator
        } else {
            @Suppress("DEPRECATION")
            app.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
        }
    }

    /** What this device's vibration motor can do. Asked once, then remembered. */
    fun support(context: Context): DeviceSupport {
        cachedSupport?.let { return it }
        val found = try {
            detect(vibrator(context))
        } catch (e: RuntimeException) {
            DeviceSupport(hasVibrator = false, amplitudeControl = false, predefined = false)
        }
        cachedSupport = found
        return found
    }

    private fun detect(vibrator: Vibrator?): DeviceSupport {
        if (vibrator == null || !vibrator.hasVibrator()) {
            return DeviceSupport(hasVibrator = false, amplitudeControl = false, predefined = false)
        }
        val amplitude = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && vibrator.hasAmplitudeControl()
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            return DeviceSupport(hasVibrator = true, amplitudeControl = amplitude, predefined = false)
        }
        // Android 10 has the effects but cannot say which the motor really has.
        var click = EffectSupport.UNKNOWN
        var tick = EffectSupport.UNKNOWN
        var heavy = EffectSupport.UNKNOWN
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val answers = vibrator.areEffectsSupported(
                VibrationEffect.EFFECT_CLICK, VibrationEffect.EFFECT_TICK, VibrationEffect.EFFECT_HEAVY_CLICK
            )
            fun answer(index: Int) = when (answers.getOrNull(index)) {
                Vibrator.VIBRATION_EFFECT_SUPPORT_YES -> EffectSupport.YES
                Vibrator.VIBRATION_EFFECT_SUPPORT_NO -> EffectSupport.NO
                else -> EffectSupport.UNKNOWN
            }
            click = answer(0)
            tick = answer(1)
            heavy = answer(2)
        }
        return DeviceSupport(true, amplitude, true, click, tick, heavy)
    }

    /** The system's own "vibrate on touch" switch. Taken as on when it cannot be read. */
    fun systemTouchFeedback(context: Context): Boolean = try {
        @Suppress("DEPRECATION")
        Settings.System.getInt(context.contentResolver, Settings.System.HAPTIC_FEEDBACK_ENABLED, 1) != 0
    } catch (e: RuntimeException) {
        true
    }

    // endregion

    /**
     * Plays the vibration and the sound for [event] and returns everything that was chosen,
     * the visual included (drawing it is the caller's part).
     */
    fun perform(
        context: Context,
        event: FeedbackEvent,
        keyClass: KeyClass = KeyClass.NORMAL,
        settings: FeedbackSettings = settings(prefs(context)),
        characterKey: Boolean = keyClass == KeyClass.NORMAL
    ): Decision {
        val decision = FeedbackLogic.decide(
            settings, event, keyClass, support(context), systemTouchFeedback(context), characterKey
        )
        vibrate(context, decision.haptic, settings.systemRule)
        decision.sound?.let { play(context, it) }
        return decision
    }

    /** Loads the sounds the settings ask for, so the first key press already has its click. */
    fun prepare(context: Context, settings: FeedbackSettings = settings(prefs(context))) {
        if (settings.sound) ensureSounds(context, settings.soundKind, settings.soundStream)
    }

    /**
     * Gives every button under [root] the feedback of a session control. The buttons keep
     * their click listeners; a button that already has a touch listener must not be passed.
     */
    @SuppressLint("ClickableViewAccessibility")
    fun bindControls(root: View?) {
        when (root) {
            null -> return
            is Button, is ImageButton -> root.setOnTouchListener { view, motion ->
                if (motion.actionMasked == MotionEvent.ACTION_DOWN && view.isEnabled) {
                    perform(view.context, FeedbackEvent.CONTROL)
                }
                false
            }
            is ViewGroup -> for (i in 0 until root.childCount) bindControls(root.getChildAt(i))
            else -> return
        }
    }

    // region vibration

    private fun vibrate(context: Context, haptic: Haptic, rule: SystemRule) {
        if (haptic == Haptic.None) return
        val vibrator = vibrator(context) ?: return
        try {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                val ms = (haptic as? Haptic.OneShot)?.durationMs ?: return
                @Suppress("DEPRECATION")
                vibrator.vibrate(ms.toLong(), audioAttributes(rule))
                return
            }
            val effect = when (haptic) {
                is Haptic.OneShot -> VibrationEffect.createOneShot(
                    haptic.durationMs.toLong(),
                    if (haptic.amplitude == Haptic.DEFAULT_AMPLITUDE) VibrationEffect.DEFAULT_AMPLITUDE
                    else haptic.amplitude
                )
                is Haptic.Predefined ->
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        VibrationEffect.createPredefined(
                            when (haptic.effect) {
                                Effect.TICK -> VibrationEffect.EFFECT_TICK
                                Effect.CLICK -> VibrationEffect.EFFECT_CLICK
                                Effect.HEAVY_CLICK -> VibrationEffect.EFFECT_HEAVY_CLICK
                            }
                        )
                    } else {
                        return
                    }
                Haptic.None -> return
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                // Touch usage is what the system's touch-feedback setting governs; media usage
                // is not, which is how "always vibrate" gets past it.
                val usage = if (rule == SystemRule.RESPECT) VibrationAttributes.USAGE_TOUCH else VibrationAttributes.USAGE_MEDIA
                vibrator.vibrate(effect, VibrationAttributes.createForUsage(usage))
            } else {
                @Suppress("DEPRECATION")
                vibrator.vibrate(effect, audioAttributes(rule))
            }
        } catch (e: RuntimeException) {
            // No permission, or a motor that refuses the effect: feedback is never worth a crash.
        }
    }

    private fun audioAttributes(rule: SystemRule): AudioAttributes = AudioAttributes.Builder()
        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
        .setUsage(
            if (rule == SystemRule.RESPECT) AudioAttributes.USAGE_ASSISTANCE_SONIFICATION
            else AudioAttributes.USAGE_MEDIA
        )
        .build()

    // endregion

    // region sound

    private class Sounds(val kind: SoundKind, val stream: SoundStream, val pool: SoundPool) {
        val ids = HashMap<SoundVariant, Int>()
        val loaded = HashSet<Int>()
    }

    private var sounds: Sounds? = null

    /** A sound asked for before it had loaded: played when it arrives, if that is soon. */
    private var waiting: SoundCue? = null
    private var waitingSince = 0L
    private const val WAIT_MS = 600L

    private fun ensureSounds(context: Context, kind: SoundKind, stream: SoundStream): Sounds? {
        sounds?.let { if (it.kind == kind && it.stream == stream) return it }
        sounds?.pool?.release()
        sounds = null
        return try {
            val attributes = AudioAttributes.Builder()
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                // Media follows the media volume; sonification follows the system sounds volume.
                .setUsage(
                    if (stream == SoundStream.MEDIA) AudioAttributes.USAGE_MEDIA
                    else AudioAttributes.USAGE_ASSISTANCE_SONIFICATION
                )
                .build()
            val pool = SoundPool.Builder().setMaxStreams(4).setAudioAttributes(attributes).build()
            val made = Sounds(kind, stream, pool)
            pool.setOnLoadCompleteListener { _, id, status ->
                if (status != 0 || sounds !== made) return@setOnLoadCompleteListener
                made.loaded.add(id)
                val cue = waiting ?: return@setOnLoadCompleteListener
                if (made.ids[cue.variant] == id && SystemClock.uptimeMillis() - waitingSince < WAIT_MS) {
                    waiting = null
                    pool.play(id, cue.volume, cue.volume, 1, 0, 1f)
                }
            }
            // The sounds are synthesised here and handed to the pool as small WAV files.
            val dir = File(context.applicationContext.cacheDir, "kbd_feedback").apply { mkdirs() }
            for (variant in SoundVariant.values()) {
                val file = File(dir, "${kind.id}_${variant.id}.wav")
                file.writeBytes(KeySoundSynth.wav(KeySoundSynth.render(KeySoundSynth.params(kind, variant))))
                made.ids[variant] = pool.load(file.path, 1)
            }
            sounds = made
            made
        } catch (e: Exception) {
            null
        }
    }

    private fun play(context: Context, cue: SoundCue) {
        val current = ensureSounds(context, cue.kind, cue.stream) ?: return
        val id = current.ids[cue.variant] ?: return
        if (id in current.loaded) {
            current.pool.play(id, cue.volume, cue.volume, 1, 0, 1f)
        } else {
            waiting = cue
            waitingSince = SystemClock.uptimeMillis()
        }
    }

    // endregion
}
