package com.supermarsx.uberdisplay.settings

import android.content.SharedPreferences
import android.widget.Toast
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.feedback.DeviceSupport
import com.supermarsx.uberdisplay.feedback.EffectSupport
import com.supermarsx.uberdisplay.feedback.FeedbackEvent
import com.supermarsx.uberdisplay.feedback.Haptic
import com.supermarsx.uberdisplay.feedback.HapticMode
import com.supermarsx.uberdisplay.feedback.KeyFeedback
import com.supermarsx.uberdisplay.feedback.SystemRule
import com.supermarsx.uberdisplay.feedback.VisualKind

/**
 * The Keyboard feedback rows of Input settings: says what the device's vibration motor can
 * do, and shows a row that is not in use, or that the device cannot do, disabled with the
 * reason rather than hidden.
 */
object KeyFeedbackPrefs {
    private const val KEY_SUPPORT = "kbd_fb_support"
    private const val KEY_TEST = "kbd_fb_test"
    private const val KEY_REPEAT_ENABLED = "kbd_repeat"

    fun wire(fragment: PreferenceFragmentCompat) {
        if (fragment.findPreference<Preference>(KEY_SUPPORT) == null) return
        val context = fragment.requireContext()
        val prefs = fragment.preferenceManager.sharedPreferences ?: return
        val support = KeyFeedback.support(context)

        fragment.findPreference<Preference>(KEY_SUPPORT)?.summary = supportText(fragment, support)

        /** Enabled with its usual summary ([summary], or the chosen entry), else disabled with [reason]. */
        fun row(key: String, reason: Int?, summary: Int? = null) {
            fragment.findPreference<Preference>(key)?.apply {
                isEnabled = reason == null
                when {
                    reason != null -> setSummary(reason)
                    summary != null -> setSummary(summary)
                    else -> setSummary("%s")
                }
            }
        }

        fun update() {
            if (!fragment.isAdded) return
            val settings = KeyFeedback.settings(prefs)
            val motor = support.hasVibrator
            val noMotor = if (motor) null else R.string.pref_kbd_fb_no_motor
            val keyHaptics = motor && settings.keyHaptics
            val anyHaptics = motor && (settings.keyHaptics || settings.touchpadHaptics || settings.controlHaptics)
            val needsHaptics = noMotor ?: if (keyHaptics) null else R.string.pref_kbd_fb_needs_haptics
            val needsAnyHaptics = noMotor ?: if (anyHaptics) null else R.string.pref_kbd_fb_strength_off
            val needsAny = if (keyHaptics || settings.sound) null else R.string.pref_kbd_fb_needs_any
            val needsSound = if (settings.sound) null else R.string.pref_kbd_fb_needs_sound
            val repeatOff =
                if (prefs.getBoolean(KEY_REPEAT_ENABLED, true)) null else R.string.pref_kbd_fb_needs_repeat

            row(KeyFeedback.KEY_HAPTICS, noMotor, R.string.pref_kbd_fb_haptics_summary)
            row(KeyFeedback.KEY_CONTROLS, noMotor, R.string.pref_kbd_fb_controls_summary)
            row(KeyFeedback.KEY_STRENGTH, needsAnyHaptics)
            row(
                KeyFeedback.KEY_DURATION,
                needsAnyHaptics
                    ?: if (support.mode == HapticMode.PREDEFINED) R.string.pref_kbd_fb_duration_fixed else null,
                R.string.pref_kbd_fb_duration_summary
            )
            row(KeyFeedback.KEY_HAPTIC_DOWN, needsHaptics, R.string.pref_kbd_fb_haptic_down_summary)
            row(KeyFeedback.KEY_HAPTIC_UP, needsHaptics, R.string.pref_kbd_fb_haptic_up_summary)
            row(KeyFeedback.KEY_MODIFIERS, needsAny)
            row(KeyFeedback.KEY_SPACE_ENTER, needsAny)
            // The start of a repeat is only ever felt; each repeat can also be heard.
            row(KeyFeedback.KEY_REPEAT_START, repeatOff ?: needsHaptics)
            row(KeyFeedback.KEY_REPEAT, repeatOff ?: needsAny)
            row(
                KeyFeedback.KEY_SYSTEM, needsAnyHaptics,
                when {
                    settings.systemRule == SystemRule.OVERRIDE -> R.string.kbd_fb_system_override
                    KeyFeedback.systemTouchFeedback(context) -> R.string.kbd_fb_system_respect_on
                    else -> R.string.kbd_fb_system_respect_off
                }
            )
            row(KeyFeedback.KEY_SOUND_TYPE, needsSound)
            row(KeyFeedback.KEY_SOUND_VOLUME, needsSound, R.string.pref_kbd_fb_sound_volume_summary)
            row(KeyFeedback.KEY_SOUND_STREAM, needsSound)
            row(KeyFeedback.KEY_SOUND_UP, needsSound, R.string.pref_kbd_fb_sound_up_summary)
            row(
                KeyFeedback.KEY_VISUAL_MS,
                if (settings.visual == VisualKind.NONE) R.string.pref_kbd_fb_visual_ms_off else null,
                R.string.pref_kbd_fb_visual_ms_summary
            )
            row(KEY_TEST, needsAny, R.string.pref_kbd_fb_test_summary)
            // So the test, and the first key afterwards, already have their sound.
            KeyFeedback.prepare(context, settings)
        }

        fragment.findPreference<Preference>(KEY_TEST)?.setOnPreferenceClickListener {
            val played = KeyFeedback.perform(context, FeedbackEvent.KEY_DOWN)
            if (played.haptic == Haptic.None && played.sound == null) {
                Toast.makeText(context, R.string.kbd_fb_test_silent, Toast.LENGTH_LONG).show()
            }
            true
        }

        // Follows every way a value can change: by hand, by a reset, or by a synced profile.
        // SharedPreferences keeps its listeners weakly; the observer below keeps this one alive.
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key == null || key.startsWith("kbd_") || key == KeyFeedback.KEY_TOUCHPAD_HAPTICS) update()
        }
        fragment.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onCreate(owner: LifecycleOwner) = prefs.registerOnSharedPreferenceChangeListener(listener)

            // The system's touch-feedback switch may have been changed while away.
            override fun onResume(owner: LifecycleOwner) = update()

            override fun onDestroy(owner: LifecycleOwner) = prefs.unregisterOnSharedPreferenceChangeListener(listener)
        })
        update()
    }

    private fun supportText(fragment: PreferenceFragmentCompat, support: DeviceSupport): String {
        if (!support.hasVibrator) return fragment.getString(R.string.kbd_fb_support_none)
        fun word(yes: Boolean) = fragment.getString(if (yes) R.string.kbd_fb_yes else R.string.kbd_fb_no)
        fun word(effect: EffectSupport) = fragment.getString(
            when (effect) {
                EffectSupport.YES -> R.string.kbd_fb_yes
                EffectSupport.NO -> R.string.kbd_fb_no
                EffectSupport.UNKNOWN -> R.string.kbd_fb_unknown
            }
        )
        val effects = if (support.predefined) {
            fragment.getString(
                R.string.kbd_fb_support_effects, word(support.click), word(support.tick), word(support.heavyClick)
            )
        } else {
            fragment.getString(R.string.kbd_fb_support_effects_old)
        }
        val line = fragment.getString(R.string.kbd_fb_support_line, word(support.amplitudeControl), effects)
        val mode = when (support.mode) {
            HapticMode.AMPLITUDE -> R.string.kbd_fb_mode_amplitude
            HapticMode.PREDEFINED -> R.string.kbd_fb_mode_predefined
            else -> R.string.kbd_fb_mode_plain
        }
        return line + "\n" + fragment.getString(mode)
    }
}
