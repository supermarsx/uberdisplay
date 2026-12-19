package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.transport.ConnectionSettings
import com.supermarsx.uberdisplay.transport.HostPolicy
import com.supermarsx.uberdisplay.transport.HostPolicy.Decision
import com.supermarsx.uberdisplay.transport.HostPolicy.NetKind
import com.supermarsx.uberdisplay.transport.KnownHosts
import com.supermarsx.uberdisplay.transport.UsbTether
import com.supermarsx.uberdisplay.transport.UsbTether.Iface
import com.supermarsx.uberdisplay.ui.UsbStatus
import com.supermarsx.uberdisplay.ui.UsbStatus.Facts
import com.supermarsx.uberdisplay.ui.UsbStatus.Step
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The three USB modes: which one is chosen, tether detection, admission, and the status panel. */
class UsbModeTest {
    @Test
    fun usbKindFallsBackToAutomatic() {
        assertEquals("auto", ConnectionSettings.usbKind(null))
        assertEquals("auto", ConnectionSettings.usbKind("nonsense"))
        assertEquals("adb", ConnectionSettings.usbKind("adb"))
        assertEquals("accessory", ConnectionSettings.usbKind("accessory"))
        assertEquals("tether", ConnectionSettings.usbKind("tether"))
        // The sub-mode only means something while USB is the chosen connection.
        assertFalse(ConnectionSettings(usbMode = false, usbKind = "accessory").usbAccessory)
        assertTrue(ConnectionSettings(usbMode = true, usbKind = "accessory").usbAccessory)
        assertFalse(ConnectionSettings(usbMode = false, usbKind = "tether").usbTether)
        assertTrue(ConnectionSettings(usbMode = true, usbKind = "tether").usbTether)
        assertFalse(ConnectionSettings(usbMode = true, usbKind = "adb").usbTether)
        // Automatic, the default, keeps the tether route and the accessory link usable.
        assertTrue(ConnectionSettings(usbMode = true).usbTether)
        assertTrue(ConnectionSettings(usbMode = true).usbAccessory)
    }

    @Test
    fun tetherInterfaceIsTheOneThatIsUpNamedLikeOneAndHasAnAddress() {
        val wifi = Iface("wlan0", true, listOf("192.168.1.50"))
        assertNull(UsbTether.select(emptyList()))
        assertNull(UsbTether.select(listOf(wifi)))
        // Present but not configured yet, or down.
        assertNull(UsbTether.select(listOf(wifi, Iface("rndis0", true, emptyList()))))
        assertNull(UsbTether.select(listOf(wifi, Iface("rndis0", false, listOf("192.168.42.129")))))
        assertEquals(
            UsbTether.Active("rndis0", "192.168.42.129"),
            UsbTether.select(listOf(wifi, Iface("rndis0", true, listOf("192.168.42.129"))))
        )
        assertEquals(
            UsbTether.Active("ncm0", "192.168.3.1"),
            UsbTether.select(listOf(Iface("ncm0", true, listOf("192.168.3.1")), wifi))
        )
        assertEquals(
            UsbTether.Active("usb0", "10.0.0.1"),
            UsbTether.select(listOf(Iface("usb0", true, listOf("", "10.0.0.1"))))
        )
    }

    @Test
    fun rndisIsPreferredWhenSeveralLookLikeATether() {
        val picked = UsbTether.select(
            listOf(
                Iface("usb0", true, listOf("10.0.0.1")),
                Iface("ncm0", true, listOf("192.168.3.1")),
                Iface("rndis0", true, listOf("192.168.42.129"))
            )
        )
        assertEquals("rndis0", picked?.name)
    }

    @Test
    fun tetherNames() {
        assertTrue(UsbTether.isTetherName("rndis0"))
        assertTrue(UsbTether.isTetherName("ncm0"))
        assertTrue(UsbTether.isTetherName("usb1"))
        assertFalse(UsbTether.isTetherName("wlan0"))
        assertFalse(UsbTether.isTetherName("eth0"))
        assertEquals(NetKind.USB, HostPolicy.kindOf("ncm0", false))
        assertEquals(NetKind.USB, HostPolicy.kindOf("usb0", false))
    }

    @Test
    fun tetherModeAcceptsTheCableNetworkWhateverListenOnSays() {
        assertFalse(HostPolicy.networkAllows("wifi", NetKind.USB))
        assertFalse(HostPolicy.networkAllows("ethernet", NetKind.USB))
        assertTrue(HostPolicy.networkAllows("wifi", NetKind.USB, usbTether = true))
        assertTrue(HostPolicy.networkAllows("ethernet", NetKind.USB, usbTether = true))
        // It does not open the other networks.
        assertFalse(HostPolicy.networkAllows("wifi", NetKind.ETHERNET, usbTether = true))
    }

    @Test
    fun aPcOnTheTetherIsThePcOnTheCable() {
        val tether = ConnectionSettings(
            allow = "single", singleHost = "192.168.1.20", usbMode = true, usbKind = "tether"
        )
        assertEquals(Decision.ALLOW, HostPolicy.decide(tether, "192.168.42.10", false, NetKind.USB))
        // The same address over Wi-Fi is somebody else.
        assertEquals(Decision.DENY, HostPolicy.decide(tether, "192.168.42.10", false, NetKind.WIFI))
        assertEquals(Decision.DENY, HostPolicy.decide(tether, "192.168.42.10", false))
        // Not in tether mode the cable network gets no special treatment.
        val adb = tether.copy(usbKind = "adb")
        assertEquals(Decision.DENY, HostPolicy.decide(adb, "192.168.42.10", false, NetKind.USB))
        assertEquals(Decision.ALLOW, HostPolicy.decide(adb, "127.0.0.1", true, NetKind.LOOPBACK))
        // "Only PCs I approve" still asks, as it does for the debugging bridge.
        val approved = tether.copy(allow = "approved")
        assertEquals(Decision.ASK, HostPolicy.decide(approved, "192.168.42.10", false, NetKind.USB))
    }

    @Test
    fun theAccessoryHostIsShownAsTheCable() {
        assertTrue(KnownHosts.isLoopback(KnownHosts.USB_ACCESSORY))
        assertTrue(KnownHosts.isLoopback("127.0.0.1"))
        assertFalse(KnownHosts.isLoopback("192.168.42.10"))
    }

    @Test
    fun debuggingBridgeStepsInOrder() {
        val base = Facts(kind = "adb", cable = false)
        assertEquals(Step.PLUG_CABLE, UsbStatus.nextStep(base))
        assertEquals(Step.ENABLE_DEBUGGING, UsbStatus.nextStep(base.copy(cable = true)))
        assertEquals(Step.OPEN_SCREEN, UsbStatus.nextStep(base.copy(cable = true, debugging = true)))
        val ready = base.copy(cable = true, debugging = true, listening = true)
        assertEquals(Step.PICK_USB_ON_PC, UsbStatus.nextStep(ready))
        assertEquals(Step.CONNECTED, UsbStatus.nextStep(ready.copy(linked = true)))
        assertEquals(R.string.usb_open_developer, UsbStatus.actionLabel(ready))
    }

    @Test
    fun directAccessoryStepsInOrder() {
        val base = Facts(kind = "accessory", cable = false)
        assertEquals(Step.ACCESSORY_UNSUPPORTED, UsbStatus.nextStep(base.copy(accessorySupported = false)))
        assertEquals(Step.PLUG_CABLE, UsbStatus.nextStep(base))
        assertEquals(Step.OPEN_SCREEN, UsbStatus.nextStep(base.copy(cable = true)))
        val listening = base.copy(cable = true, listening = true)
        assertEquals(Step.START_ACCESSORY_ON_PC, UsbStatus.nextStep(listening))
        assertEquals(0, UsbStatus.actionLabel(listening))
        val attached = listening.copy(accessoryAttached = true)
        assertEquals(Step.GRANT_ACCESSORY, UsbStatus.nextStep(attached))
        assertEquals(R.string.usb_action_connect, UsbStatus.actionLabel(attached))
        val granted = attached.copy(accessoryPermission = true)
        assertEquals(Step.CONNECT_ACCESSORY, UsbStatus.nextStep(granted))
        val open = granted.copy(accessoryOpen = true)
        assertEquals(Step.WAIT_ACCESSORY_HOST, UsbStatus.nextStep(open))
        assertEquals(0, UsbStatus.actionLabel(open))
        assertEquals(Step.CONNECTED, UsbStatus.nextStep(open.copy(linked = true)))
        // An attached accessory proves the cable even when the cable check cannot tell.
        assertEquals(
            Step.GRANT_ACCESSORY,
            UsbStatus.nextStep(base.copy(listening = true, accessoryAttached = true))
        )
    }

    @Test
    fun tetheringStepsInOrder() {
        val base = Facts(kind = "tether", cable = false, port = 1445)
        assertEquals(Step.PLUG_CABLE, UsbStatus.nextStep(base))
        assertEquals(Step.ENABLE_TETHER, UsbStatus.nextStep(base.copy(cable = true)))
        val up = base.copy(cable = true, tether = UsbTether.Active("rndis0", "192.168.42.129"))
        assertEquals(Step.OPEN_SCREEN, UsbStatus.nextStep(up))
        assertEquals(Step.DIAL_TETHER, UsbStatus.nextStep(up.copy(listening = true)))
        assertEquals(Step.CONNECTED, UsbStatus.nextStep(up.copy(listening = true, linked = true)))
        assertEquals(R.string.usb_action_tether, UsbStatus.actionLabel(base))
    }
}
