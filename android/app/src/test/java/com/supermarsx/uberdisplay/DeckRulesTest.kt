package com.supermarsx.uberdisplay

import android.view.KeyEvent
import com.supermarsx.uberdisplay.input.KeyboardLayouts
import com.supermarsx.uberdisplay.input.deck.DeckClicks
import com.supermarsx.uberdisplay.input.deck.DeckKeyboardFit
import com.supermarsx.uberdisplay.input.deck.DeckTyping
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeckKeyboardFitTest {
    @Test
    fun theLargestSizeThatFitsIsPicked() {
        // 40 dp keys: full needs 920 wide, tenkeyless 740, 75 % and 60 % 600.
        assertEquals("full", DeckKeyboardFit.pick(1000f, 400f, 40f))
        assertEquals("full", DeckKeyboardFit.pick(920f, 400f, 40f))
        assertEquals("tkl", DeckKeyboardFit.pick(919f, 400f, 40f))
        assertEquals("tkl", DeckKeyboardFit.pick(740f, 400f, 40f))
        assertEquals("75", DeckKeyboardFit.pick(739f, 400f, 40f))
        assertEquals("75", DeckKeyboardFit.pick(600f, 400f, 40f))
    }

    @Test
    fun aShortFrameDropsTheFunctionRow() {
        // 28 dp is the least a 40 dp key may be tall: six rows need 161.84, five need 140.
        assertEquals("75", DeckKeyboardFit.pick(700f, 162f, 40f))
        assertEquals("60", DeckKeyboardFit.pick(700f, 161f, 40f))
        assertEquals("60", DeckKeyboardFit.pick(1400f, 150f, 40f))
        assertEquals("60", DeckKeyboardFit.pick(700f, 140f, 40f))
    }

    @Test
    fun theCompactBoardIsTheLastResort() {
        assertEquals("phone", DeckKeyboardFit.pick(599f, 400f, 40f))
        assertEquals("phone", DeckKeyboardFit.pick(700f, 139f, 40f))
        assertEquals("phone", DeckKeyboardFit.pick(0f, 0f, 40f))
    }

    @Test
    fun aSmallerMinimumKeyLetsLargerBoardsIn() {
        assertEquals("tkl", DeckKeyboardFit.pick(800f, 400f, 40f))
        assertEquals("full", DeckKeyboardFit.pick(800f, 400f, 30f))
    }

    @Test
    fun aFixedSizeIsUsedWhateverTheFrame() {
        assertEquals("full", DeckKeyboardFit.pick(100f, 50f, 40f, fixed = "full"))
        assertEquals("60", DeckKeyboardFit.pick(2000f, 900f, 40f, fixed = "60"))
        assertEquals("phone", DeckKeyboardFit.pick(2000f, 900f, 40f, fixed = "phone"))
        // Automatic, nothing, or a name that is not a size: the fit decides.
        assertEquals("full", DeckKeyboardFit.pick(2000f, 900f, 40f, fixed = "auto"))
        assertEquals("full", DeckKeyboardFit.pick(2000f, 900f, 40f, fixed = null))
        assertEquals("full", DeckKeyboardFit.pick(2000f, 900f, 40f, fixed = "numpad"))
    }

    @Test
    fun theSizeTableMatchesTheKeyboardLayouts() {
        for (size in DeckKeyboardFit.SIZES + DeckKeyboardFit.COMPACT) {
            val rows = KeyboardLayouts.build(size.name)
            val units = rows.maxOf { row -> row.sumOf { it.width.toDouble() } }.toFloat()
            assertEquals("${size.name} units", size.units, units, 1e-3f)
            val weight = rows.size - if (KeyboardLayouts.hasFunctionRow(size.name)) 0.22f else 0f
            assertEquals("${size.name} rows", size.rows, weight, 1e-3f)
        }
    }
}

class DeckTypingTest {
    private var now = 1_000L
    private val typing = DeckTyping { now }.apply { windowMs = 300L }

    private fun tap(code: Int) {
        typing.key(code, true)
        now += 40
        typing.key(code, false)
    }

    @Test
    fun aTouchIsAcceptedWhenNothingWasTyped() {
        assertTrue(typing.accepts(8f))
        assertEquals(DeckTyping.Verdict.ACCEPT, typing.judge(8f))
    }

    @Test
    fun newTouchesAreIgnoredWhileAKeyIsDownAndForTheWindowAfterIt() {
        typing.key(KeyEvent.KEYCODE_A, true)
        now += 5_000
        // Still held, however long ago it went down.
        assertEquals(DeckTyping.Verdict.TYPING, typing.judge(8f))
        typing.key(KeyEvent.KEYCODE_A, false)
        now += 299
        assertFalse(typing.accepts(8f))
        now += 1
        assertTrue(typing.accepts(8f))
    }

    @Test
    fun theWindowIsConfigurableAndCanBeTurnedOff() {
        typing.windowMs = 1_000L
        tap(KeyEvent.KEYCODE_SPACE)
        now += 999
        assertFalse(typing.accepts(8f))
        now += 1
        assertTrue(typing.accepts(8f))
        tap(KeyEvent.KEYCODE_SPACE)
        typing.palmEnabled = false
        assertTrue(typing.accepts(8f))
        typing.palmEnabled = true
        typing.windowMs = 0L
        assertTrue(typing.accepts(8f))
    }

    @Test
    fun keyRepeatKeepsTheWindowOpen() {
        typing.key(KeyEvent.KEYCODE_DEL, true)
        repeat(5) {
            now += 45
            typing.key(KeyEvent.KEYCODE_DEL, true)
        }
        typing.key(KeyEvent.KEYCODE_DEL, false)
        now += 200
        assertFalse(typing.accepts(8f))
    }

    @Test
    fun modifiersDoNotBlockThePadAndApplyToIt() {
        typing.key(KeyEvent.KEYCODE_CTRL_LEFT, true)
        assertTrue("Ctrl+scroll works at once", typing.accepts(8f))
        assertEquals(setOf(KeyEvent.KEYCODE_CTRL_LEFT), typing.modifiers())
        typing.key(KeyEvent.KEYCODE_SHIFT_RIGHT, true)
        assertEquals(setOf(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_SHIFT_RIGHT), typing.modifiers())
        assertTrue(typing.holds(KeyEvent.KEYCODE_CTRL_LEFT))
        typing.key(KeyEvent.KEYCODE_CTRL_LEFT, false)
        assertFalse(typing.holds(KeyEvent.KEYCODE_CTRL_LEFT))
        assertTrue(typing.accepts(8f))
        // A character key while Shift is held is typing; Shift stays held for the pad.
        tap(KeyEvent.KEYCODE_A)
        assertFalse(typing.accepts(8f))
        assertEquals(setOf(KeyEvent.KEYCODE_SHIFT_RIGHT), typing.modifiers())
    }

    @Test
    fun everyModifierKeyIsKnown() {
        for (code in listOf(
            KeyEvent.KEYCODE_SHIFT_LEFT, KeyEvent.KEYCODE_SHIFT_RIGHT, KeyEvent.KEYCODE_CTRL_LEFT,
            KeyEvent.KEYCODE_CTRL_RIGHT, KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_ALT_RIGHT,
            KeyEvent.KEYCODE_META_LEFT, KeyEvent.KEYCODE_META_RIGHT
        )) assertTrue("$code", DeckTyping.isModifier(code))
        assertFalse(DeckTyping.isModifier(KeyEvent.KEYCODE_A))
        assertFalse(DeckTyping.isModifier(KeyEvent.KEYCODE_CAPS_LOCK))
    }

    @Test
    fun largeContactsAreIgnoredWheneverTheyStart() {
        typing.maxContact = 30f
        assertEquals(DeckTyping.Verdict.LARGE, typing.judge(31f))
        assertEquals(DeckTyping.Verdict.ACCEPT, typing.judge(30f))
        // Unknown size (0) is never large; the check can be turned off.
        assertTrue(typing.accepts(0f))
        typing.maxContact = 0f
        assertTrue(typing.accepts(500f))
        // Large wins over typing as the reason.
        typing.maxContact = 30f
        tap(KeyEvent.KEYCODE_A)
        assertEquals(DeckTyping.Verdict.LARGE, typing.judge(80f))
    }

    @Test
    fun aTouchThatBeganBeforeAKeyPressIsNotJudgedAgain() {
        // The rule is applied once, when the touch starts: accepted here...
        assertTrue(typing.accepts(8f))
        // ...and typing afterwards only affects touches that start later. A drag in
        // progress, or a locked drag, has no further question to ask.
        tap(KeyEvent.KEYCODE_A)
        assertFalse("a new touch is ignored", typing.accepts(8f))
        now += 300
        assertTrue(typing.accepts(8f))
    }

    @Test
    fun resetForgetsHeldKeysAndTheWindow() {
        typing.key(KeyEvent.KEYCODE_CTRL_LEFT, true)
        typing.key(KeyEvent.KEYCODE_A, true)
        typing.reset()
        assertTrue(typing.modifiers().isEmpty())
        assertTrue(typing.accepts(8f))
    }

    @Test
    fun aFinishedClickUsesUpLatchedModifiersButMovingAndScrollingDoNot() {
        val clicks = DeckClicks()
        // Moving and scrolling never change the button mask: nothing is fed, nothing used up.
        assertFalse(clicks.buttons(0))
        assertFalse("button down", clicks.buttons(1))
        assertFalse("second button joins", clicks.buttons(3))
        assertFalse("one let go, one still held", clicks.buttons(2))
        assertTrue("all let go: the click ended", clicks.buttons(0))
        assertFalse(clicks.buttons(0))
        // A locked drag holds the button for as long as it lasts; it counts once, at its end.
        assertFalse(clicks.buttons(1))
        assertTrue(clicks.buttons(0))
        clicks.buttons(1)
        clicks.reset()
        assertFalse(clicks.buttons(0))
    }
}

class DeckPrefsTest {
    private fun state(
        preset: String? = "below",
        size: String? = "auto",
        extra: String? = "none",
        palmTyping: Boolean = true,
        palmLarge: Boolean = true,
        sticky: Boolean = true
    ) = com.supermarsx.uberdisplay.settings.DeckPrefs.state(preset, size, extra, palmTyping, palmLarge, sticky)

    @Test
    fun theDefaultsUseEveryRowButTheThirdRegionOnes() {
        val s = state()
        assertTrue(s.padShare && s.minKey && s.palmTime && s.largeSize && s.clickUsesLatch)
        assertFalse(s.extraPlace)
    }

    @Test
    fun dependentRowsFollowTheSettingTheyDependOn() {
        assertFalse(state(preset = "custom").padShare)
        assertTrue(state(preset = "split").padShare)
        assertFalse(state(size = "tkl").minKey)
        assertTrue(state(size = null).minKey)
        assertTrue(state(extra = "macros").extraPlace)
        assertTrue(state(extra = "numpad").extraPlace)
        assertFalse(state(extra = null).extraPlace)
        assertFalse(state(palmTyping = false).palmTime)
        assertFalse(state(palmLarge = false).largeSize)
        assertFalse(state(sticky = false).clickUsesLatch)
    }
}

class DeckSyncTest {
    private val isSynced = com.supermarsx.uberdisplay.sync.SyncedSettings::isSynced
    private val isFrameKey = com.supermarsx.uberdisplay.settings.SettingsProfile::isFrameKey

    @Test
    fun theSettingsAndTheCustomFramesAreSynced() {
        for (key in listOf("deck_preset", "deck_pad_share", "deck_palm_ms", "deck_kbd_land_width", "deck_ov_pad_port_y")) {
            assertTrue(key, isSynced(key))
        }
    }

    @Test
    fun onlyTheStoredFrameFieldsAreFrameKeys() {
        for (prefix in listOf("deck_kbd", "deck_pad", "deck_ov_kbd", "deck_ov_pad")) {
            for (orientation in listOf("land", "port")) {
                for (field in listOf("width", "height", "opacity", "anchor", "x", "y")) {
                    assertTrue(isFrameKey("${prefix}_${orientation}_$field"))
                }
            }
        }
        // Settings with a row of their own, and anything else under the prefix, are not.
        for (key in listOf("deck_kbd_size", "deck_pad_share", "deck_preset", "deck_kbd_land_secret", "deck_kbd_width")) {
            assertFalse(key, isFrameKey(key))
        }
    }
}
