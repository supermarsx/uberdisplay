package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.feedback.Adjust
import com.supermarsx.uberdisplay.feedback.DeviceSupport
import com.supermarsx.uberdisplay.feedback.Effect
import com.supermarsx.uberdisplay.feedback.EffectSupport
import com.supermarsx.uberdisplay.feedback.FeedbackEvent
import com.supermarsx.uberdisplay.feedback.FeedbackLogic
import com.supermarsx.uberdisplay.feedback.FeedbackSettings
import com.supermarsx.uberdisplay.feedback.Haptic
import com.supermarsx.uberdisplay.feedback.HapticMode
import com.supermarsx.uberdisplay.feedback.KeyAfterglow
import com.supermarsx.uberdisplay.feedback.KeyClass
import com.supermarsx.uberdisplay.feedback.SoundKind
import com.supermarsx.uberdisplay.feedback.SoundStream
import com.supermarsx.uberdisplay.feedback.SoundVariant
import com.supermarsx.uberdisplay.feedback.Strength
import com.supermarsx.uberdisplay.feedback.SystemRule
import com.supermarsx.uberdisplay.feedback.Visual
import com.supermarsx.uberdisplay.feedback.VisualKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class KeyFeedbackLogicTest {
    private val amplitude = DeviceSupport(hasVibrator = true, amplitudeControl = true, predefined = true,
        click = EffectSupport.YES, tick = EffectSupport.YES, heavyClick = EffectSupport.YES)
    private val effectsOnly = amplitude.copy(amplitudeControl = false)
    private val plain = DeviceSupport(hasVibrator = true, amplitudeControl = false, predefined = false)
    private val noMotor = DeviceSupport(hasVibrator = false, amplitudeControl = false, predefined = false)
    private val defaults = FeedbackSettings()

    private fun decide(
        settings: FeedbackSettings = defaults,
        event: FeedbackEvent = FeedbackEvent.KEY_DOWN,
        keyClass: KeyClass = KeyClass.NORMAL,
        support: DeviceSupport = amplitude,
        system: Boolean = true
    ) = FeedbackLogic.decide(settings, event, keyClass, support, system)

    @Test
    fun defaultsVibrateOnKeyDownOnlyWithNoSoundAndAHighlight() {
        val down = decide()
        assertEquals(Haptic.OneShot(20, 120), down.haptic)
        assertNull(down.sound)
        assertEquals(Visual(VisualKind.HIGHLIGHT, 60), down.visual)
        for (event in listOf(FeedbackEvent.KEY_UP, FeedbackEvent.REPEAT_START, FeedbackEvent.REPEAT, FeedbackEvent.CONTROL)) {
            assertEquals(event.name, Haptic.None, decide(event = event).haptic)
        }
    }

    @Test
    fun deviceModeFollowsWhatTheMotorCanDo() {
        assertEquals(HapticMode.AMPLITUDE, amplitude.mode)
        assertEquals(HapticMode.PREDEFINED, effectsOnly.mode)
        assertEquals(HapticMode.PLAIN, plain.mode)
        assertEquals(HapticMode.NONE, noMotor.mode)
        val noneReported = effectsOnly.copy(click = EffectSupport.NO, tick = EffectSupport.NO, heavyClick = EffectSupport.NO)
        assertEquals(HapticMode.PLAIN, noneReported.mode)
        // "Not reported" still plays: the system has a fallback.
        assertEquals(HapticMode.PREDEFINED, effectsOnly.copy(click = EffectSupport.UNKNOWN).mode)
    }

    @Test
    fun strengthSetsTheAmplitudeWhereTheDeviceHasAmplitudeControl() {
        fun amp(strength: Strength) =
            (decide(defaults.copy(strength = strength)).haptic as Haptic.OneShot).amplitude
        assertEquals(60, amp(Strength.LIGHT))
        assertEquals(120, amp(Strength.NORMAL))
        assertEquals(204, amp(Strength.STRONG))
        // The duration is the setting, whatever the strength.
        assertEquals(Haptic.OneShot(35, 204), decide(defaults.copy(strength = Strength.STRONG, durationMs = 35)).haptic)
    }

    @Test
    fun amplitudeAndDurationStayInRange() {
        val loud = defaults.copy(strength = Strength.STRONG, spaceEnter = Adjust.STRONGER, durationMs = 5000)
        assertEquals(Haptic.OneShot(200, 255), decide(loud, keyClass = KeyClass.SPACE_ENTER).haptic)
        val faint = defaults.copy(strength = Strength.LIGHT, hapticUp = true, modifiers = Adjust.LIGHTER, durationMs = 0)
        val up = decide(faint, FeedbackEvent.KEY_UP, KeyClass.MODIFIER).haptic as Haptic.OneShot
        assertEquals(1, up.durationMs)
        assertTrue(up.amplitude in 1..255)
    }

    @Test
    fun withoutAmplitudeControlStrengthPicksAPredefinedEffect() {
        fun effect(strength: Strength) = decide(defaults.copy(strength = strength), support = effectsOnly).haptic
        assertEquals(Haptic.Predefined(Effect.TICK), effect(Strength.LIGHT))
        assertEquals(Haptic.Predefined(Effect.CLICK), effect(Strength.NORMAL))
        assertEquals(Haptic.Predefined(Effect.HEAVY_CLICK), effect(Strength.STRONG))
    }

    @Test
    fun aMissingPredefinedEffectFallsBackToTheNearestOneTheDeviceHas() {
        val noHeavy = effectsOnly.copy(heavyClick = EffectSupport.NO)
        assertEquals(Haptic.Predefined(Effect.CLICK), decide(defaults.copy(strength = Strength.STRONG), support = noHeavy).haptic)
        val heavyOnly = effectsOnly.copy(click = EffectSupport.NO, tick = EffectSupport.NO)
        assertEquals(Haptic.Predefined(Effect.HEAVY_CLICK), decide(defaults.copy(strength = Strength.LIGHT), support = heavyOnly).haptic)
        val noClick = effectsOnly.copy(click = EffectSupport.NO)
        // A tie goes to the weaker effect.
        assertEquals(Effect.TICK, FeedbackLogic.nearestEffect(Effect.CLICK, noClick))
    }

    @Test
    fun aPlainMotorGetsALongerPulseForMoreStrength() {
        fun pulse(strength: Strength) = decide(defaults.copy(strength = strength), support = plain).haptic
        assertEquals(Haptic.OneShot(10, Haptic.DEFAULT_AMPLITUDE), pulse(Strength.LIGHT))
        assertEquals(Haptic.OneShot(20, Haptic.DEFAULT_AMPLITUDE), pulse(Strength.NORMAL))
        assertEquals(Haptic.OneShot(34, Haptic.DEFAULT_AMPLITUDE), pulse(Strength.STRONG))
    }

    @Test
    fun noMotorNeverVibratesButStillSoundsAndShows() {
        val all = defaults.copy(sound = true, hapticUp = true, controlHaptics = true, repeat = Adjust.SAME, repeatStart = Adjust.SAME)
        for (event in FeedbackEvent.values()) {
            assertEquals(event.name, Haptic.None, decide(all, event, support = noMotor).haptic)
        }
        val down = decide(all, support = noMotor)
        assertEquals(SoundVariant.KEY, down.sound?.variant)
        assertEquals(VisualKind.HIGHLIGHT, down.visual.kind)
    }

    @Test
    fun theSystemTouchFeedbackSettingIsRespectedOrOverriddenByChoice() {
        assertEquals(Haptic.None, decide(system = false).haptic)
        assertEquals(
            Haptic.OneShot(20, 120),
            decide(defaults.copy(systemRule = SystemRule.OVERRIDE), system = false).haptic
        )
        // The setting is about vibration only.
        val sounding = defaults.copy(sound = true)
        assertEquals(SoundVariant.KEY, decide(sounding, system = false).sound?.variant)
        assertEquals(VisualKind.HIGHLIGHT, decide(system = false).visual.kind)
    }

    @Test
    fun keyDownAndKeyUpAreSwitchedSeparately() {
        val both = defaults.copy(hapticUp = true)
        assertEquals(Haptic.OneShot(20, 120), decide(both).haptic)
        // A release is half the press.
        assertEquals(Haptic.OneShot(20, 60), decide(both, FeedbackEvent.KEY_UP).haptic)
        val upOnly = defaults.copy(hapticDown = false, hapticUp = true)
        assertEquals(Haptic.None, decide(upOnly).haptic)
        assertEquals(Haptic.OneShot(20, 60), decide(upOnly, FeedbackEvent.KEY_UP).haptic)
        // The master switch wins over both.
        assertEquals(Haptic.None, decide(both.copy(keyHaptics = false), FeedbackEvent.KEY_UP).haptic)
    }

    @Test
    fun modifiersAndSpaceEnterHaveFeedbackOfTheirOwn() {
        val settings = defaults.copy(modifiers = Adjust.LIGHTER, spaceEnter = Adjust.STRONGER)
        assertEquals(Haptic.OneShot(20, 60), decide(settings, keyClass = KeyClass.MODIFIER).haptic)
        assertEquals(Haptic.OneShot(20, 180), decide(settings, keyClass = KeyClass.SPACE_ENTER).haptic)
        assertEquals(Haptic.OneShot(20, 120), decide(settings).haptic)
        val silentModifiers = defaults.copy(modifiers = Adjust.OFF, sound = true, hapticUp = true, soundUp = true)
        for (event in listOf(FeedbackEvent.KEY_DOWN, FeedbackEvent.KEY_UP)) {
            val modifier = decide(silentModifiers, event, KeyClass.MODIFIER)
            assertEquals(Haptic.None, modifier.haptic)
            assertNull(modifier.sound)
            // The key is still lit.
            assertEquals(VisualKind.HIGHLIGHT, modifier.visual.kind)
        }
    }

    @Test
    fun keyClassComesFromTheKey() {
        assertEquals(KeyClass.MODIFIER, KeyClass.of(modifier = true, keyCode = 59))
        assertEquals(KeyClass.SPACE_ENTER, KeyClass.of(false, 62))
        assertEquals(KeyClass.SPACE_ENTER, KeyClass.of(false, 66))
        assertEquals(KeyClass.SPACE_ENTER, KeyClass.of(false, 160))
        assertEquals(KeyClass.NORMAL, KeyClass.of(false, 29))
    }

    @Test
    fun repeatStartAndRepeatFollowTheirOwnSettings() {
        val settings = defaults.copy(repeatStart = Adjust.STRONGER, repeat = Adjust.LIGHTER, sound = true)
        val start = decide(settings, FeedbackEvent.REPEAT_START)
        assertEquals(Haptic.OneShot(20, 180), start.haptic)
        // The start of a repeat is felt, not heard.
        assertNull(start.sound)
        val each = decide(settings, FeedbackEvent.REPEAT, KeyClass.SPACE_ENTER)
        assertEquals(Haptic.OneShot(20, 60), each.haptic)
        assertEquals(SoundVariant.LARGE, each.sound?.variant)
        assertEquals(0.3f, each.sound!!.volume, 0.001f)
        // Off by default, and nothing repeats when keys do not vibrate at all.
        assertNull(decide(defaults.copy(sound = true), FeedbackEvent.REPEAT).sound)
        assertEquals(Haptic.None, decide(settings.copy(keyHaptics = false), FeedbackEvent.REPEAT_START).haptic)
    }

    @Test
    fun theMacroPadSharesTheKeySettings() {
        val settings = defaults.copy(sound = true, modifiers = Adjust.OFF, spaceEnter = Adjust.OFF)
        val macro = decide(settings, FeedbackEvent.MACRO)
        assertEquals(Haptic.OneShot(20, 120), macro.haptic)
        assertEquals(SoundVariant.KEY, macro.sound?.variant)
        assertEquals(Visual.NONE, macro.visual)
        val off = decide(settings.copy(keyHaptics = false, sound = false), FeedbackEvent.MACRO)
        assertEquals(Haptic.None, off.haptic)
        assertNull(off.sound)
    }

    @Test
    fun theTouchpadClickHasItsOwnSwitchAndIsLighter() {
        val click = decide(defaults.copy(keyHaptics = false, sound = true), FeedbackEvent.TOUCHPAD_CLICK)
        assertEquals(Haptic.OneShot(20, 60), click.haptic)
        assertNull(click.sound)
        assertEquals(Visual.NONE, click.visual)
        assertEquals(Haptic.None, decide(defaults.copy(touchpadHaptics = false), FeedbackEvent.TOUCHPAD_CLICK).haptic)
        assertEquals(
            Haptic.Predefined(Effect.TICK),
            decide(event = FeedbackEvent.TOUCHPAD_CLICK, support = effectsOnly).haptic
        )
    }

    @Test
    fun sessionControlsVibrateOnlyWhenSwitchedOn() {
        assertEquals(Haptic.None, decide(event = FeedbackEvent.CONTROL).haptic)
        val on = defaults.copy(controlHaptics = true, keyHaptics = false, sound = true)
        val control = decide(on, FeedbackEvent.CONTROL)
        assertEquals(Haptic.OneShot(20, 60), control.haptic)
        assertNull(control.sound)
    }

    @Test
    fun soundPicksTheKindTheVariantTheVolumeAndTheStream() {
        val settings = defaults.copy(
            sound = true, soundKind = SoundKind.TYPEWRITER, soundVolume = 80, soundStream = SoundStream.MEDIA
        )
        val key = decide(settings).sound!!
        assertEquals(SoundKind.TYPEWRITER, key.kind)
        assertEquals(SoundVariant.KEY, key.variant)
        assertEquals(0.8f, key.volume, 0.001f)
        assertEquals(SoundStream.MEDIA, key.stream)
        assertEquals(SoundVariant.MODIFIER, decide(settings, keyClass = KeyClass.MODIFIER).sound?.variant)
        assertEquals(SoundVariant.LARGE, decide(settings, keyClass = KeyClass.SPACE_ENTER).sound?.variant)
        // Sound does not depend on vibration.
        assertEquals(key, decide(settings.copy(keyHaptics = false), support = noMotor).sound)
    }

    @Test
    fun keyUpSoundIsItsOwnSwitchAndQuieter() {
        val settings = defaults.copy(sound = true, soundVolume = 100)
        assertNull(decide(settings, FeedbackEvent.KEY_UP).sound)
        val up = decide(settings.copy(soundUp = true), FeedbackEvent.KEY_UP).sound!!
        assertEquals(SoundVariant.RELEASE, up.variant)
        assertEquals(0.6f, up.volume, 0.001f)
        // Not without the sound itself.
        assertNull(decide(defaults.copy(soundUp = true), FeedbackEvent.KEY_UP).sound)
    }

    @Test
    fun soundVolumeNeverPassesFullAndZeroIsSilence() {
        val loud = defaults.copy(sound = true, soundVolume = 100, spaceEnter = Adjust.STRONGER)
        assertEquals(1f, decide(loud, keyClass = KeyClass.SPACE_ENTER).sound!!.volume, 0f)
        assertNull(decide(defaults.copy(sound = true, soundVolume = 0)).sound)
        assertEquals(1f, decide(defaults.copy(sound = true, soundVolume = 900)).sound!!.volume, 0f)
    }

    @Test
    fun visualIsHighlightPopupOrNone() {
        val popup = defaults.copy(visual = VisualKind.POPUP, visualMs = 150)
        assertEquals(Visual(VisualKind.POPUP, 150), decide(popup).visual)
        assertEquals(Visual(VisualKind.POPUP, 150), decide(popup, FeedbackEvent.KEY_UP).visual)
        // Wide and modifier keys are lit, not previewed; so is a key that is not a character.
        assertEquals(VisualKind.HIGHLIGHT, decide(popup, keyClass = KeyClass.MODIFIER).visual.kind)
        assertEquals(VisualKind.HIGHLIGHT, decide(popup, keyClass = KeyClass.SPACE_ENTER).visual.kind)
        assertEquals(
            VisualKind.HIGHLIGHT,
            FeedbackLogic.decide(popup, FeedbackEvent.KEY_DOWN, KeyClass.NORMAL, amplitude, true, characterKey = false).visual.kind
        )
        assertEquals(Visual.NONE, decide(defaults.copy(visual = VisualKind.NONE)).visual)
        // The visual does not depend on vibration or sound.
        assertEquals(VisualKind.HIGHLIGHT, decide(defaults.copy(keyHaptics = false), support = noMotor).visual.kind)
    }

    @Test
    fun storedValuesMapToSettingsAndUnknownOnesToTheDefault() {
        assertEquals(Strength.LIGHT, Strength.of("light"))
        assertEquals(Strength.STRONG, Strength.of("strong"))
        assertEquals(Strength.NORMAL, Strength.of(null))
        assertEquals(Adjust.OFF, Adjust.of("off", Adjust.SAME))
        assertEquals(Adjust.LIGHTER, Adjust.of("lighter", Adjust.SAME))
        assertEquals(Adjust.SAME, Adjust.of("nonsense", Adjust.SAME))
        assertEquals(SystemRule.OVERRIDE, SystemRule.of("override"))
        assertEquals(SystemRule.RESPECT, SystemRule.of(null))
        assertEquals(SoundKind.MECHANICAL, SoundKind.of("mechanical"))
        assertEquals(SoundKind.SOFT, SoundKind.of("?"))
        assertEquals(SoundStream.MEDIA, SoundStream.of("media"))
        assertEquals(SoundStream.SYSTEM, SoundStream.of(null))
        assertEquals(VisualKind.POPUP, VisualKind.of("popup"))
        assertEquals(VisualKind.NONE, VisualKind.of("none"))
        assertEquals(VisualKind.HIGHLIGHT, VisualKind.of(null))
    }

    @Test
    fun aReleasedKeyStaysLitForTheSetTime() {
        val glow = KeyAfterglow()
        val key = Any()
        assertFalse(glow.lit(key, 0))
        glow.released(key, 1000, 60)
        assertTrue(glow.lit(key, 1000))
        assertTrue(glow.lit(key, 1059))
        assertFalse(glow.lit(key, 1060))
        assertTrue(glow.isEmpty)
        glow.released(key, 2000, 0)
        assertFalse(glow.lit(key, 2000))
        glow.released(key, 3000, 60)
        glow.clear()
        assertFalse(glow.lit(key, 3001))
    }
}
