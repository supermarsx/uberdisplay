package com.supermarsx.uberdisplay.ui

import android.content.Context
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.transport.AccessoryLink
import com.supermarsx.uberdisplay.transport.ConnectionSettings
import com.supermarsx.uberdisplay.transport.HostSession
import com.supermarsx.uberdisplay.transport.HostRegistry
import com.supermarsx.uberdisplay.transport.TransportStatus
import com.supermarsx.uberdisplay.transport.UsbAuto
import com.supermarsx.uberdisplay.transport.UsbTether

/**
 * The USB status panel: for the chosen USB mode, what the tablet can see (cable, debugging,
 * accessory, tether) and the one thing the user should do next.
 */
object UsbStatus {
    /** Everything the panel is made from, gathered in one go. */
    data class Facts(
        /** [ConnectionSettings.USB_ADB], [ConnectionSettings.USB_ACCESSORY] or [ConnectionSettings.USB_TETHER]. */
        val kind: String,
        /** Plugged into a computer's USB port. */
        val cable: Boolean,
        val debugging: Boolean = false,
        val accessorySupported: Boolean = true,
        val accessoryAttached: Boolean = false,
        val accessoryPermission: Boolean = false,
        val accessoryOpen: Boolean = false,
        val accessoryError: String? = null,
        val tether: UsbTether.Active? = null,
        /** The app is listening for a PC (a session screen is open, or "listen always"). */
        val listening: Boolean = false,
        /** A PC is connected over the cable right now. */
        val linked: Boolean = false,
        val port: Int = 0,
        /** The USB mode setting itself; [kind] is the path in effect, which differs in Automatic. */
        val chosen: String = kind,
        /** In Automatic: why [kind] is the one in effect. */
        val autoReason: UsbAuto.Reason? = null,
        /** In Automatic: a better path than [kind] could be enabled. */
        val autoBetter: Boolean = false
    )

    enum class Step {
        PLUG_CABLE, ENABLE_DEBUGGING, OPEN_SCREEN, PICK_USB_ON_PC,
        ACCESSORY_UNSUPPORTED, START_ACCESSORY_ON_PC, GRANT_ACCESSORY, CONNECT_ACCESSORY, WAIT_ACCESSORY_HOST,
        ENABLE_TETHER, DIAL_TETHER,
        CONNECTED
    }

    /** The one thing to do next, in the order a person would meet the obstacles. */
    fun nextStep(facts: Facts): Step = when (facts.kind) {
        ConnectionSettings.USB_ACCESSORY -> when {
            facts.linked -> Step.CONNECTED
            !facts.accessorySupported -> Step.ACCESSORY_UNSUPPORTED
            // An attached accessory proves the cable, whatever the cable check says.
            !facts.cable && !facts.accessoryAttached -> Step.PLUG_CABLE
            !facts.listening -> Step.OPEN_SCREEN
            !facts.accessoryAttached -> Step.START_ACCESSORY_ON_PC
            !facts.accessoryPermission -> Step.GRANT_ACCESSORY
            !facts.accessoryOpen -> Step.CONNECT_ACCESSORY
            else -> Step.WAIT_ACCESSORY_HOST
        }
        ConnectionSettings.USB_TETHER -> when {
            facts.linked -> Step.CONNECTED
            // An active tether proves the cable too.
            !facts.cable && facts.tether == null -> Step.PLUG_CABLE
            facts.tether == null -> Step.ENABLE_TETHER
            !facts.listening -> Step.OPEN_SCREEN
            else -> Step.DIAL_TETHER
        }
        else -> when {
            facts.linked -> Step.CONNECTED
            !facts.cable -> Step.PLUG_CABLE
            !facts.debugging -> Step.ENABLE_DEBUGGING
            !facts.listening -> Step.OPEN_SCREEN
            else -> Step.PICK_USB_ON_PC
        }
    }

    /** Reads the device. Not instant on every tablet, so keep it off the main thread in loops. */
    fun gather(context: Context): Facts {
        val settings = SessionUi.settings(context)
        val chosen = settings.usbKind
        val auto = chosen == ConnectionSettings.USB_AUTO
        val accessory = if (auto || chosen == ConnectionSettings.USB_ACCESSORY) AccessoryLink.status(context) else null
        val tether = if (auto || chosen == ConnectionSettings.USB_TETHER) UsbTether.current() else null
        val active = TransportStatus.tcpActive
        val overAccessory = TransportStatus.linkTransport == HostSession.TRANSPORT_ACCESSORY
        val cable = UsbCheck.cablePlugged(context)
        val debugging = (auto || chosen == ConnectionSettings.USB_ADB) && UsbCheck.debuggingEnabled(context)
        var reason: UsbAuto.Reason? = null
        var better = false
        val kind = if (!auto) chosen else {
            val inputs = UsbAuto.Inputs(
                cable = cable,
                accessorySupported = accessory?.supported ?: false,
                accessoryAttached = accessory?.attached ?: false,
                accessoryPermitted = accessory?.permission ?: false,
                tetherUp = tether != null,
                debugging = debugging,
                connectedKind = when {
                    !active -> null
                    overAccessory -> ConnectionSettings.USB_ACCESSORY
                    TransportStatus.lastHostRoute == HostRegistry.ROUTE_USB_TETHER -> ConnectionSettings.USB_TETHER
                    else -> ConnectionSettings.USB_ADB
                }
            )
            val choice = UsbAuto.pick(inputs)
            reason = choice.reason
            better = UsbAuto.betterPossible(inputs, choice)
            choice.kind
        }
        return Facts(
            chosen = chosen,
            autoReason = reason,
            autoBetter = better,
            kind = kind,
            cable = cable,
            debugging = debugging,
            accessorySupported = accessory?.supported ?: true,
            accessoryAttached = accessory?.attached ?: false,
            accessoryPermission = accessory?.permission ?: false,
            accessoryOpen = accessory?.open ?: false,
            accessoryError = accessory?.error,
            tether = tether,
            listening = SessionUi.link() != SessionUi.Link.OFF,
            linked = active && (auto || when (kind) {
                ConnectionSettings.USB_ACCESSORY -> overAccessory
                else -> !overAccessory
            }),
            port = settings.port
        )
    }

    /** "Automatic: using the debugging bridge. No accessory link from the PC, tethering is off." */
    fun autoLine(context: Context, facts: Facts): String? {
        val reason = facts.autoReason ?: return null
        val using = context.getString(
            when (facts.kind) {
                ConnectionSettings.USB_ACCESSORY -> R.string.usb_auto_using_accessory
                ConnectionSettings.USB_TETHER -> R.string.usb_auto_using_tether
                else -> R.string.usb_auto_using_adb
            }
        )
        val why = context.getString(
            when (reason) {
                UsbAuto.Reason.CONNECTED -> R.string.usb_auto_why_connected
                UsbAuto.Reason.ACCESSORY_ATTACHED -> R.string.usb_auto_why_accessory
                UsbAuto.Reason.TETHER_UP -> R.string.usb_auto_why_tether
                UsbAuto.Reason.DEBUGGING_ON -> R.string.usb_auto_why_adb
                UsbAuto.Reason.NOTHING_YET -> R.string.usb_auto_why_nothing
            }
        )
        val head = if (reason == UsbAuto.Reason.NOTHING_YET) why
        else context.getString(R.string.usb_auto_line, using, why)
        val better = when {
            !facts.autoBetter || reason == UsbAuto.Reason.CONNECTED -> null
            facts.kind == ConnectionSettings.USB_TETHER -> context.getString(R.string.usb_auto_better_accessory)
            facts.accessorySupported -> context.getString(R.string.usb_auto_better_both)
            else -> context.getString(R.string.usb_auto_better_tether)
        }
        return if (better == null) head else "$head $better"
    }

    private fun mark(context: Context, ok: Boolean, yes: Int, no: Int): String =
        context.getString(if (ok) R.string.usb_mark_yes else R.string.usb_mark_no) + " " +
            context.getString(if (ok) yes else no)

    /** One line per thing detected, for the chosen mode. */
    fun detected(context: Context, facts: Facts): List<String> {
        val lines = ArrayList<String>()
        autoLine(context, facts)?.let { lines.add(it) }
        lines.add(mark(context, facts.cable || facts.accessoryAttached || facts.tether != null,
            R.string.usb_check_cable_on, R.string.usb_check_cable_off))
        when (facts.kind) {
            ConnectionSettings.USB_ACCESSORY -> {
                if (!facts.accessorySupported) {
                    lines.add(mark(context, false, R.string.usb_acc_unsupported, R.string.usb_acc_unsupported))
                } else {
                    lines.add(mark(context, facts.accessoryAttached, R.string.usb_acc_attached_on, R.string.usb_acc_attached_off))
                    lines.add(mark(context, facts.accessoryPermission, R.string.usb_acc_permission_on, R.string.usb_acc_permission_off))
                    lines.add(mark(context, facts.accessoryOpen, R.string.usb_acc_open_on, R.string.usb_acc_open_off))
                }
                facts.accessoryError?.let { lines.add(context.getString(R.string.usb_acc_error, it)) }
            }
            ConnectionSettings.USB_TETHER -> {
                val tether = facts.tether
                lines.add(
                    if (tether != null) {
                        context.getString(R.string.usb_mark_yes) + " " +
                            context.getString(R.string.usb_tether_on, tether.name, tether.address)
                    } else {
                        mark(context, false, R.string.usb_tether_off, R.string.usb_tether_off)
                    }
                )
            }
            else -> lines.add(mark(context, facts.debugging, R.string.usb_check_debug_on, R.string.usb_check_debug_off))
        }
        lines.add(mark(context, facts.listening, R.string.usb_listening_on, R.string.usb_listening_off))
        return lines
    }

    fun nextText(context: Context, facts: Facts): String = when (nextStep(facts)) {
        Step.PLUG_CABLE -> context.getString(R.string.usb_next_plug)
        Step.ENABLE_DEBUGGING -> context.getString(R.string.usb_next_debugging)
        Step.OPEN_SCREEN -> context.getString(R.string.usb_next_open_screen)
        Step.PICK_USB_ON_PC -> context.getString(R.string.usb_next_pick_adb)
        Step.ACCESSORY_UNSUPPORTED -> context.getString(R.string.usb_next_acc_unsupported)
        Step.START_ACCESSORY_ON_PC -> context.getString(R.string.usb_next_acc_start)
        Step.GRANT_ACCESSORY -> context.getString(R.string.usb_next_acc_grant)
        Step.CONNECT_ACCESSORY -> context.getString(R.string.usb_next_acc_connect)
        Step.WAIT_ACCESSORY_HOST -> context.getString(R.string.usb_next_acc_wait)
        Step.ENABLE_TETHER -> context.getString(R.string.usb_next_tether_enable)
        Step.DIAL_TETHER -> context.getString(
            R.string.usb_next_tether_dial, facts.tether?.address.orEmpty(), facts.port
        )
        Step.CONNECTED -> context.getString(R.string.usb_next_connected)
    }

    /** The whole panel as text: what is detected, a blank line, what to do next. */
    fun text(context: Context, facts: Facts): String =
        detected(context, facts).joinToString("\n") + "\n\n" +
            context.getString(R.string.usb_next_label, nextText(context, facts))

    /** The label of the one button the panel offers for [facts], or 0 for none. */
    fun actionLabel(facts: Facts): Int = when (facts.kind) {
        ConnectionSettings.USB_ACCESSORY ->
            if (facts.accessoryAttached && !facts.accessoryOpen) R.string.usb_action_connect else 0
        ConnectionSettings.USB_TETHER -> R.string.usb_action_tether
        else -> R.string.usb_open_developer
    }

    /** Does what the button of [actionLabel] says. */
    fun runAction(context: Context, facts: Facts) {
        when (facts.kind) {
            ConnectionSettings.USB_ACCESSORY -> {
                // Connecting needs the listener; a session screen normally starts it.
                SessionUi.ensureStarted(context)
                AccessoryLink.connectFromUser()
            }
            ConnectionSettings.USB_TETHER -> {
                if (!UsbTether.openSettings(context)) {
                    android.widget.Toast.makeText(context, R.string.usb_tether_no_settings, android.widget.Toast.LENGTH_LONG).show()
                }
            }
            else -> if (!UsbCheck.openDeveloperOptions(context)) {
                android.widget.Toast.makeText(context, R.string.usb_developer_hint, android.widget.Toast.LENGTH_LONG).show()
            }
        }
    }
}
