package com.supermarsx.uberdisplay.transport

/**
 * The USB mode "Automatic": every USB path is usable at once (the direct accessory link is
 * accepted when a PC opens one, and the listener stays reachable for the debugging bridge
 * and for a USB tether interface), and this says which one is in effect and why.
 *
 * Order when more than one is possible: direct accessory, then USB tethering, then the
 * debugging bridge. The accessory link needs no debugging and no network setup; tethering
 * is a real network link over the cable; the debugging bridge depends on USB debugging
 * and on adb on the PC.
 */
object UsbAuto {
    enum class Reason {
        /** A PC is connected; the path is the one it used. */
        CONNECTED,

        /** A PC has opened the direct accessory link. */
        ACCESSORY_ATTACHED,

        /** USB tethering is on and no accessory link is open. */
        TETHER_UP,

        /** USB debugging is on; no accessory link, tethering is off. */
        DEBUGGING_ON,

        /** Nothing usable yet: the mode named is the one to set up next. */
        NOTHING_YET
    }

    data class Inputs(
        val cable: Boolean,
        val accessorySupported: Boolean,
        val accessoryAttached: Boolean,
        val accessoryPermitted: Boolean,
        val tetherUp: Boolean,
        val debugging: Boolean,
        /** The path of the PC connected right now, or null when none is. */
        val connectedKind: String? = null
    )

    data class Choice(val kind: String, val reason: Reason)

    fun pick(inputs: Inputs): Choice = when {
        inputs.connectedKind != null ->
            Choice(ConnectionSettings.usbKind(inputs.connectedKind).let { if (it == ConnectionSettings.USB_AUTO) ConnectionSettings.USB_ADB else it }, Reason.CONNECTED)
        // Attached is enough: permission is the next step on that path, not a reason to
        // fall back to a worse one.
        inputs.accessorySupported && inputs.accessoryAttached ->
            Choice(ConnectionSettings.USB_ACCESSORY, Reason.ACCESSORY_ATTACHED)
        inputs.tetherUp -> Choice(ConnectionSettings.USB_TETHER, Reason.TETHER_UP)
        inputs.debugging -> Choice(ConnectionSettings.USB_ADB, Reason.DEBUGGING_ON)
        // Nothing works yet. The accessory link needs nothing done on the device, so it is
        // the one to aim for where the device supports it.
        inputs.accessorySupported -> Choice(ConnectionSettings.USB_ACCESSORY, Reason.NOTHING_YET)
        else -> Choice(ConnectionSettings.USB_ADB, Reason.NOTHING_YET)
    }

    /** True when a path better than [choice] exists that the person could enable. */
    fun betterPossible(inputs: Inputs, choice: Choice): Boolean = when (choice.kind) {
        ConnectionSettings.USB_ACCESSORY -> false
        ConnectionSettings.USB_TETHER -> inputs.accessorySupported
        else -> true
    }
}
