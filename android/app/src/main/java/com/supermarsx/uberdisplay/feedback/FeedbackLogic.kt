package com.supermarsx.uberdisplay.feedback

import kotlin.math.abs
import kotlin.math.roundToInt

/** What happened that may deserve feedback. */
enum class FeedbackEvent { KEY_DOWN, KEY_UP, REPEAT_START, REPEAT, MACRO, TOUCHPAD_CLICK, CONTROL }

/** The kinds of key that can have feedback of their own. */
enum class KeyClass {
    NORMAL, MODIFIER, SPACE_ENTER;

    companion object {
        // android.view.KeyEvent key codes, kept as numbers so this file needs no Android.
        private const val KEYCODE_SPACE = 62
        private const val KEYCODE_ENTER = 66
        private const val KEYCODE_NUMPAD_ENTER = 160

        fun of(modifier: Boolean, keyCode: Int): KeyClass = when {
            modifier -> MODIFIER
            keyCode == KEYCODE_SPACE || keyCode == KEYCODE_ENTER || keyCode == KEYCODE_NUMPAD_ENTER -> SPACE_ENTER
            else -> NORMAL
        }
    }
}

/** The stored values of `kbd_haptic_strength`. */
enum class Strength(val scale: Float) {
    LIGHT(0.5f), NORMAL(1f), STRONG(1.7f);

    companion object {
        fun of(value: String?): Strength = when (value) {
            "light" -> LIGHT
            "strong" -> STRONG
            else -> NORMAL
        }
    }
}

/** How one kind of key or event differs from an ordinary key press. */
enum class Adjust(val scale: Float) {
    SAME(1f), LIGHTER(0.5f), STRONGER(1.5f), OFF(0f);

    companion object {
        fun of(value: String?, fallback: Adjust): Adjust = when (value) {
            "same" -> SAME
            "lighter" -> LIGHTER
            "stronger" -> STRONGER
            "off" -> OFF
            else -> fallback
        }
    }
}

/** Whether the system's own touch-feedback switch is obeyed. */
enum class SystemRule {
    RESPECT, OVERRIDE;

    companion object {
        fun of(value: String?): SystemRule = if (value == "override") OVERRIDE else RESPECT
    }
}

enum class SoundKind(val id: String) {
    SOFT("soft"), MECHANICAL("mechanical"), TYPEWRITER("typewriter");

    companion object {
        fun of(value: String?): SoundKind = values().firstOrNull { it.id == value } ?: SOFT
    }
}

/** The versions of one sound: an ordinary key, a modifier, a large key and a key release. */
enum class SoundVariant(val id: String) { KEY("key"), MODIFIER("modifier"), LARGE("large"), RELEASE("release") }

enum class SoundStream {
    MEDIA, SYSTEM;

    companion object {
        fun of(value: String?): SoundStream = if (value == "media") MEDIA else SYSTEM
    }
}

enum class VisualKind {
    NONE, HIGHLIGHT, POPUP;

    companion object {
        fun of(value: String?): VisualKind = when (value) {
            "none" -> NONE
            "popup" -> POPUP
            else -> HIGHLIGHT
        }
    }
}

/** Every feedback setting. The defaults match the `android:defaultValue`s in prefs_input.xml. */
data class FeedbackSettings(
    /** `kbd_haptics`: keys and the macro pad vibrate. */
    val keyHaptics: Boolean = true,
    val strength: Strength = Strength.NORMAL,
    val durationMs: Int = 20,
    val hapticDown: Boolean = true,
    val hapticUp: Boolean = false,
    val modifiers: Adjust = Adjust.SAME,
    val spaceEnter: Adjust = Adjust.SAME,
    val repeatStart: Adjust = Adjust.OFF,
    val repeat: Adjust = Adjust.OFF,
    val systemRule: SystemRule = SystemRule.RESPECT,
    /** `touchpad_haptics`. */
    val touchpadHaptics: Boolean = true,
    val controlHaptics: Boolean = false,
    /** `kbd_sound`. */
    val sound: Boolean = false,
    /** 0 to 100. */
    val soundVolume: Int = 50,
    val soundKind: SoundKind = SoundKind.SOFT,
    val soundStream: SoundStream = SoundStream.SYSTEM,
    val soundUp: Boolean = false,
    val visual: VisualKind = VisualKind.HIGHLIGHT,
    val visualMs: Int = 60
)

/** What the system says about one predefined effect. */
enum class EffectSupport {
    YES, NO,

    /** The system does not say; it plays the effect or its own fallback. */
    UNKNOWN;

    val usable: Boolean get() = this != NO
}

/** How vibration is produced on a device. */
enum class HapticMode {
    /** No vibration motor. */
    NONE,

    /** One pulse with the set duration and an amplitude from the strength. */
    AMPLITUDE,

    /** The system's predefined effects tick, click and heavy click. */
    PREDEFINED,

    /** One pulse at the motor's only strength; the strength changes its length. */
    PLAIN
}

data class DeviceSupport(
    val hasVibrator: Boolean,
    val amplitudeControl: Boolean,
    /** Predefined effects exist on this Android version (10 and later). */
    val predefined: Boolean,
    val click: EffectSupport = EffectSupport.NO,
    val tick: EffectSupport = EffectSupport.NO,
    val heavyClick: EffectSupport = EffectSupport.NO
) {
    val mode: HapticMode
        get() = when {
            !hasVibrator -> HapticMode.NONE
            amplitudeControl -> HapticMode.AMPLITUDE
            predefined && (click.usable || tick.usable || heavyClick.usable) -> HapticMode.PREDEFINED
            else -> HapticMode.PLAIN
        }

    fun supports(effect: Effect): Boolean = predefined && when (effect) {
        Effect.TICK -> tick.usable
        Effect.CLICK -> click.usable
        Effect.HEAVY_CLICK -> heavyClick.usable
    }
}

/** Predefined effects, weakest first. */
enum class Effect { TICK, CLICK, HEAVY_CLICK }

sealed class Haptic {
    object None : Haptic()

    /** [amplitude] is 1 to 255, or [DEFAULT_AMPLITUDE] for the motor's own. */
    data class OneShot(val durationMs: Int, val amplitude: Int) : Haptic()

    data class Predefined(val effect: Effect) : Haptic()

    companion object {
        const val DEFAULT_AMPLITUDE = -1
    }
}

/** [volume] is 0 to 1, exclusive of 0. */
data class SoundCue(val kind: SoundKind, val variant: SoundVariant, val volume: Float, val stream: SoundStream)

data class Visual(val kind: VisualKind, val durationMs: Int) {
    companion object {
        val NONE = Visual(VisualKind.NONE, 0)
    }
}

data class Decision(val haptic: Haptic, val sound: SoundCue?, val visual: Visual)

/**
 * Chooses the feedback for one event: which vibration, which sound and which visual. No
 * Android here; [com.supermarsx.uberdisplay.feedback.KeyFeedback] gathers the inputs and
 * plays the result.
 */
object FeedbackLogic {
    const val BASE_AMPLITUDE = 120
    const val MAX_DURATION_MS = 200

    /** A key release is always lighter than its press. */
    const val RELEASE_SCALE = 0.5f

    fun decide(
        settings: FeedbackSettings,
        event: FeedbackEvent,
        keyClass: KeyClass,
        support: DeviceSupport,
        /** The system's own touch-feedback (vibrate on touch) switch. */
        systemTouchFeedback: Boolean,
        /** A character key, the only kind that gets a popup preview. */
        characterKey: Boolean = keyClass == KeyClass.NORMAL
    ): Decision {
        val adjust = adjust(settings, event, keyClass)
        return Decision(
            haptic(settings, event, adjust, support, systemTouchFeedback),
            sound(settings, event, keyClass, adjust),
            visual(settings, event, keyClass, characterKey)
        )
    }

    /** How [event] on a key of [keyClass] differs from an ordinary key press. */
    fun adjust(settings: FeedbackSettings, event: FeedbackEvent, keyClass: KeyClass): Adjust = when (event) {
        FeedbackEvent.KEY_DOWN, FeedbackEvent.KEY_UP -> when (keyClass) {
            KeyClass.NORMAL -> Adjust.SAME
            KeyClass.MODIFIER -> settings.modifiers
            KeyClass.SPACE_ENTER -> settings.spaceEnter
        }
        FeedbackEvent.REPEAT_START -> settings.repeatStart
        FeedbackEvent.REPEAT -> settings.repeat
        FeedbackEvent.MACRO -> Adjust.SAME
        // A click and a control are small things next to a key.
        FeedbackEvent.TOUCHPAD_CLICK, FeedbackEvent.CONTROL -> Adjust.LIGHTER
    }

    /** True when the settings alone ask for vibration on [event]. */
    fun hapticWanted(settings: FeedbackSettings, event: FeedbackEvent): Boolean = when (event) {
        FeedbackEvent.KEY_DOWN -> settings.keyHaptics && settings.hapticDown
        FeedbackEvent.KEY_UP -> settings.keyHaptics && settings.hapticUp
        FeedbackEvent.REPEAT_START, FeedbackEvent.REPEAT, FeedbackEvent.MACRO -> settings.keyHaptics
        FeedbackEvent.TOUCHPAD_CLICK -> settings.touchpadHaptics
        FeedbackEvent.CONTROL -> settings.controlHaptics
    }

    fun haptic(
        settings: FeedbackSettings,
        event: FeedbackEvent,
        adjust: Adjust,
        support: DeviceSupport,
        systemTouchFeedback: Boolean
    ): Haptic {
        if (!hapticWanted(settings, event) || adjust == Adjust.OFF) return Haptic.None
        if (settings.systemRule == SystemRule.RESPECT && !systemTouchFeedback) return Haptic.None
        var scale = settings.strength.scale * adjust.scale
        if (event == FeedbackEvent.KEY_UP) scale *= RELEASE_SCALE
        val duration = settings.durationMs.coerceIn(1, MAX_DURATION_MS)
        return when (support.mode) {
            HapticMode.NONE -> Haptic.None
            HapticMode.AMPLITUDE ->
                Haptic.OneShot(duration, (BASE_AMPLITUDE * scale).roundToInt().coerceIn(1, 255))
            HapticMode.PREDEFINED -> Haptic.Predefined(nearestEffect(effectFor(scale), support))
            HapticMode.PLAIN ->
                Haptic.OneShot((duration * scale).roundToInt().coerceIn(1, MAX_DURATION_MS), Haptic.DEFAULT_AMPLITUDE)
        }
    }

    /** The predefined effect for a strength: light is a tick, normal a click, strong a heavy click. */
    fun effectFor(scale: Float): Effect = when {
        scale < 0.75f -> Effect.TICK
        scale < 1.5f -> Effect.CLICK
        else -> Effect.HEAVY_CLICK
    }

    /** [wanted] when the device has it, else the closest effect it has (the weaker on a tie). */
    fun nearestEffect(wanted: Effect, support: DeviceSupport): Effect =
        Effect.values().filter { support.supports(it) }
            .minWithOrNull(compareBy<Effect> { abs(it.ordinal - wanted.ordinal) }.thenBy { it.ordinal })
            ?: wanted

    fun sound(settings: FeedbackSettings, event: FeedbackEvent, keyClass: KeyClass, adjust: Adjust): SoundCue? {
        if (!settings.sound || adjust == Adjust.OFF) return null
        val variant = when (event) {
            FeedbackEvent.KEY_DOWN, FeedbackEvent.REPEAT -> when (keyClass) {
                KeyClass.NORMAL -> SoundVariant.KEY
                KeyClass.MODIFIER -> SoundVariant.MODIFIER
                KeyClass.SPACE_ENTER -> SoundVariant.LARGE
            }
            FeedbackEvent.KEY_UP -> if (settings.soundUp) SoundVariant.RELEASE else return null
            FeedbackEvent.MACRO -> SoundVariant.KEY
            // The start of a repeat is felt, not heard; a click and a control make no key sound.
            FeedbackEvent.REPEAT_START, FeedbackEvent.TOUCHPAD_CLICK, FeedbackEvent.CONTROL -> return null
        }
        var volume = settings.soundVolume.coerceIn(0, 100) / 100f
        volume *= when (adjust) {
            Adjust.LIGHTER -> 0.6f
            Adjust.STRONGER -> 1.3f
            else -> 1f
        }
        if (event == FeedbackEvent.KEY_UP) volume *= 0.6f
        volume = volume.coerceAtMost(1f)
        if (volume <= 0f) return null
        return SoundCue(settings.soundKind, variant, volume, settings.soundStream)
    }

    fun visual(
        settings: FeedbackSettings,
        event: FeedbackEvent,
        keyClass: KeyClass,
        characterKey: Boolean
    ): Visual {
        val onKey = event == FeedbackEvent.KEY_DOWN || event == FeedbackEvent.KEY_UP ||
            event == FeedbackEvent.REPEAT_START || event == FeedbackEvent.REPEAT
        if (!onKey || settings.visual == VisualKind.NONE) return Visual.NONE
        // Only character keys get a preview; wide and modifier keys are lit instead.
        val popup = settings.visual == VisualKind.POPUP && characterKey && keyClass == KeyClass.NORMAL
        return Visual(if (popup) VisualKind.POPUP else VisualKind.HIGHLIGHT, settings.visualMs.coerceIn(0, 1000))
    }
}

/**
 * Which keys stay lit for a moment after they are let go, so that a quick tap is still seen.
 * Keys are any object; the keyboard view passes its own.
 */
class KeyAfterglow {
    private val until = HashMap<Any, Long>()

    fun released(key: Any, now: Long, lingerMs: Int) {
        if (lingerMs > 0) until[key] = now + lingerMs else until.remove(key)
    }

    fun lit(key: Any, now: Long): Boolean {
        val end = until[key] ?: return false
        if (now < end) return true
        until.remove(key)
        return false
    }

    fun clear() = until.clear()

    val isEmpty: Boolean get() = until.isEmpty()
}
