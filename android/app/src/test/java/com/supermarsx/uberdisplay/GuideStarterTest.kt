package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.GuideSettingsFragment
import com.supermarsx.uberdisplay.ui.GuideSettingsFragment.Starter
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The guide never replaces a macro pad the person made without asking. */
class GuideStarterTest {
    private val defaults = listOf("Copy" to "ctrl+c", "Paste" to "ctrl+v")

    @Test
    fun recognisesWhatThePadHolds() {
        assertEquals(Starter.EMPTY, GuideSettingsFragment.starterOf(emptyList(), defaults))
        assertEquals(Starter.GENERAL, GuideSettingsFragment.starterOf(defaults.toList(), defaults))
        assertEquals(Starter.CUSTOM, GuideSettingsFragment.starterOf(defaults + ("Save" to "ctrl+s"), defaults))
        assertEquals(Starter.CUSTOM, GuideSettingsFragment.starterOf(listOf("Copy" to "ctrl+insert", "Paste" to "ctrl+v"), defaults))
    }

    @Test
    fun onlyAPadWithOwnButtonsNeedsConfirmation() {
        assertTrue(GuideSettingsFragment.needsConfirmation(Starter.CUSTOM))
        assertFalse(GuideSettingsFragment.needsConfirmation(Starter.GENERAL))
        assertFalse(GuideSettingsFragment.needsConfirmation(Starter.EMPTY))
    }
}
