package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.PermissionList
import com.supermarsx.uberdisplay.ui.PermissionList.Action
import com.supermarsx.uberdisplay.ui.PermissionList.Id
import com.supermarsx.uberdisplay.ui.PermissionList.State
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PermissionListTest {
    private val fresh = PermissionList.Facts(
        microphoneGranted = false, cameraGranted = false,
        accessorySupported = true, accessoryGranted = false,
        batteryApplies = true, batteryExempt = false,
        calibrationAppInstalled = false
    )

    private fun row(facts: PermissionList.Facts, id: Id) = PermissionList.rows(facts).first { it.id == id }

    @Test
    fun listsEveryEntryOnceAndOnlyTheNetworkIsRequired() {
        val rows = PermissionList.rows(fresh)
        assertEquals(Id.values().toList(), rows.map { it.id })
        assertEquals(listOf(Id.NETWORK), rows.filter { it.required }.map { it.id })
    }

    @Test
    fun runtimePermissionsAskThenPointToAppSettingsOnceBlocked() {
        assertEquals(State.NOT_ALLOWED, row(fresh, Id.MICROPHONE).state)
        assertEquals(Action.REQUEST, row(fresh, Id.MICROPHONE).action)
        assertEquals(PermissionList.MICROPHONE, row(fresh, Id.MICROPHONE).permission)
        val blocked = fresh.copy(microphoneBlocked = true, cameraBlocked = true)
        assertEquals(Action.APP_SETTINGS, row(blocked, Id.MICROPHONE).action)
        assertEquals(Action.APP_SETTINGS, row(blocked, Id.CAMERA).action)
        val granted = fresh.copy(microphoneGranted = true, cameraGranted = true, cameraBlocked = true)
        assertEquals(State.ALLOWED, row(granted, Id.MICROPHONE).state)
        assertEquals(Action.NONE, row(granted, Id.MICROPHONE).action)
        // Granted wins over a stale "blocked".
        assertEquals(Action.NONE, row(granted, Id.CAMERA).action)
    }

    @Test
    fun aDeviceWithoutACameraNeedsNoCameraPermission() {
        val none = row(fresh.copy(hasCamera = false), Id.CAMERA)
        assertEquals(State.NOT_NEEDED, none.state)
        assertEquals(Action.NONE, none.action)
    }

    @Test
    fun vibrationIsGivenAtInstallAndNeverRequired() {
        val vibrate = row(fresh, Id.VIBRATE)
        assertEquals(State.ALLOWED, vibrate.state)
        assertEquals(Action.NONE, vibrate.action)
        assertFalse(vibrate.required)
        assertNull(vibrate.permission)
        assertEquals(State.NOT_NEEDED, row(fresh.copy(hasVibrator = false), Id.VIBRATE).state)
    }

    @Test
    fun usbAccessoryNeverHasAButton() {
        assertEquals(State.WHEN_USED, row(fresh, Id.USB_ACCESSORY).state)
        assertEquals(State.ALLOWED, row(fresh.copy(accessoryGranted = true), Id.USB_ACCESSORY).state)
        assertEquals(State.NOT_NEEDED, row(fresh.copy(accessorySupported = false), Id.USB_ACCESSORY).state)
        for (facts in listOf(fresh, fresh.copy(accessoryGranted = true), fresh.copy(accessorySupported = false))) {
            assertEquals(Action.NONE, row(facts, Id.USB_ACCESSORY).action)
            assertNull(PermissionList.actionText(row(facts, Id.USB_ACCESSORY)))
        }
    }

    @Test
    fun batteryOpensTheSystemScreenWhereverItExists() {
        assertEquals(State.NOT_ALLOWED, row(fresh, Id.BATTERY).state)
        assertEquals(Action.BATTERY_SETTINGS, row(fresh, Id.BATTERY).action)
        // Still reachable when exempt, to switch it back.
        val exempt = row(fresh.copy(batteryExempt = true), Id.BATTERY)
        assertEquals(State.ALLOWED, exempt.state)
        assertEquals(Action.BATTERY_SETTINGS, exempt.action)
        val old = row(fresh.copy(batteryApplies = false), Id.BATTERY)
        assertEquals(State.NOT_NEEDED, old.state)
        assertEquals(Action.NONE, old.action)
        assertFalse(old.required)
    }

    @Test
    fun everyStateAndActionHasText() {
        assertEquals(State.values().size, State.values().map { PermissionList.stateText(it) }.toSet().size)
        assertTrue(PermissionList.rows(fresh).filter { it.action != Action.NONE }.all { PermissionList.actionText(it) != null })
    }
}
