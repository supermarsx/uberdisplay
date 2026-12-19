package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.transport.ConnectionSettings
import com.supermarsx.uberdisplay.transport.UsbAuto
import com.supermarsx.uberdisplay.transport.UsbAuto.Reason
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Automatic USB mode: direct accessory, then tethering, then the debugging bridge. */
class UsbAutoTest {
    private val flags = listOf(false, true)

    @Test
    fun everyCombinationFollowsTheOrder() {
        var checked = 0
        for (cable in flags) for (supported in flags) for (attached in flags) for (permitted in flags)
            for (tether in flags) for (debugging in flags) {
                val inputs = UsbAuto.Inputs(cable, supported, attached, permitted, tether, debugging)
                val choice = UsbAuto.pick(inputs)
                val expected = when {
                    supported && attached -> ConnectionSettings.USB_ACCESSORY to Reason.ACCESSORY_ATTACHED
                    tether -> ConnectionSettings.USB_TETHER to Reason.TETHER_UP
                    debugging -> ConnectionSettings.USB_ADB to Reason.DEBUGGING_ON
                    supported -> ConnectionSettings.USB_ACCESSORY to Reason.NOTHING_YET
                    else -> ConnectionSettings.USB_ADB to Reason.NOTHING_YET
                }
                assertEquals("$inputs", expected.first, choice.kind)
                assertEquals("$inputs", expected.second, choice.reason)
                checked++
            }
        assertEquals(64, checked)
    }

    @Test
    fun permissionDoesNotChangeThePathOnlyTheNextStep() {
        val base = UsbAuto.Inputs(true, true, true, false, true, true)
        assertEquals(ConnectionSettings.USB_ACCESSORY, UsbAuto.pick(base).kind)
        assertEquals(ConnectionSettings.USB_ACCESSORY, UsbAuto.pick(base.copy(accessoryPermitted = true)).kind)
    }

    @Test
    fun aConnectedPcDecidesWhateverElseIsPossible() {
        val all = UsbAuto.Inputs(true, true, true, true, true, true)
        for (kind in listOf(ConnectionSettings.USB_ADB, ConnectionSettings.USB_TETHER, ConnectionSettings.USB_ACCESSORY)) {
            val choice = UsbAuto.pick(all.copy(connectedKind = kind))
            assertEquals(kind, choice.kind)
            assertEquals(Reason.CONNECTED, choice.reason)
        }
    }

    @Test
    fun anAttachedAccessoryOnADeviceWithoutSupportIsIgnored() {
        val choice = UsbAuto.pick(UsbAuto.Inputs(true, false, true, true, false, true))
        assertEquals(ConnectionSettings.USB_ADB, choice.kind)
    }

    @Test
    fun saysWhenABetterPathCouldBeEnabled() {
        val adb = UsbAuto.Inputs(true, true, false, false, false, true)
        assertTrue(UsbAuto.betterPossible(adb, UsbAuto.pick(adb)))
        val tether = adb.copy(tetherUp = true)
        assertTrue(UsbAuto.betterPossible(tether, UsbAuto.pick(tether)))
        assertFalse(UsbAuto.betterPossible(tether.copy(accessorySupported = false), UsbAuto.pick(tether.copy(accessorySupported = false))))
        val accessory = adb.copy(accessoryAttached = true)
        assertFalse(UsbAuto.betterPossible(accessory, UsbAuto.pick(accessory)))
    }

    @Test
    fun automaticIsTheDefaultAndExplicitModesStay() {
        assertEquals("auto", ConnectionSettings.usbKind(null))
        assertEquals("auto", ConnectionSettings.usbKind("nonsense"))
        assertEquals("adb", ConnectionSettings.usbKind("adb"))
        assertEquals("accessory", ConnectionSettings.usbKind("accessory"))
        assertEquals("tether", ConnectionSettings.usbKind("tether"))
        // Automatic keeps both the accessory link and the tether route usable.
        val auto = ConnectionSettings(usbMode = true, usbKind = "auto")
        assertTrue(auto.usbAccessory)
        assertTrue(auto.usbTether)
        val adb = ConnectionSettings(usbMode = true, usbKind = "adb")
        assertFalse(adb.usbAccessory)
        assertFalse(adb.usbTether)
        assertFalse(ConnectionSettings(usbMode = false, usbKind = "auto").usbAccessory)
    }
}
