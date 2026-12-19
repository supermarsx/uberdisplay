package com.supermarsx.uberdisplay.ui

import android.content.Context
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.transport.Discovery
import com.supermarsx.uberdisplay.transport.HostRegistry
import com.supermarsx.uberdisplay.transport.KnownHosts
import com.supermarsx.uberdisplay.transport.TransportStatus

/** The words for which PC is connected, how, and whether this device is announced. */
object HostText {
    /** The remembered PC that is connected right now, if it is one. */
    fun connectedRecord(context: Context): HostRegistry.Record? {
        if (!TransportStatus.tcpActive) return null
        val records = HostRegistry.load(SessionUi.prefs(context))
        // The id the PC reported beats the address: on the cable every PC has the same one.
        return HostRegistry.findById(records, TransportStatus.lastHostId)
            ?: HostRegistry.find(records, TransportStatus.lastHostAddress)
    }

    private fun connectedRoute(record: HostRegistry.Record?): String =
        TransportStatus.lastHostRoute.ifEmpty {
            record?.route?.takeIf { it.isNotEmpty() }
                ?: HostRegistry.guessRoute(TransportStatus.lastHostAddress)
        }

    /** "Connected to Studio PC over Wi-Fi", with the address where no name is known. */
    fun connected(context: Context): String {
        val address = TransportStatus.lastHostAddress
        val record = connectedRecord(context)
        val route = connectedRoute(record)
        val over = context.getString(overLabel(route))
        val name = record?.let(HostRegistry::displayName)
        if (route == HostRegistry.ROUTE_USB_TETHER) {
            return if (name != null) context.getString(R.string.tether_connected_to, name)
            else context.getString(R.string.tether_connected)
        }
        return when {
            name != null -> context.getString(R.string.hosts_connected_to_over, name, over)
            address.isEmpty() || address == "?" -> context.getString(R.string.link_connected)
            // On the cable there is no address worth showing.
            KnownHosts.isLoopback(address) -> context.getString(R.string.hosts_connected_usb)
            else -> context.getString(R.string.hosts_connected_to_over, address, over)
        }
    }

    /** The connected PC in a word or two: its name, its address, or "USB". Null when unknown. */
    fun connectedHost(context: Context): String? {
        val address = TransportStatus.lastHostAddress
        connectedRecord(context)?.let(HostRegistry::displayName)?.let { return it }
        return when {
            address.isEmpty() || address == "?" -> null
            KnownHosts.isLoopback(address) -> context.getString(R.string.host_usb)
            else -> address
        }
    }

    /** The transport as it reads after "over". */
    private fun overLabel(route: String): Int = when {
        route == HostRegistry.ROUTE_WIFI -> R.string.hosts_over_wifi
        route == HostRegistry.ROUTE_ETHERNET -> R.string.hosts_over_ethernet
        HostRegistry.isUsbRoute(route) -> R.string.hosts_over_usb
        else -> R.string.hosts_over_network
    }

    /** The route as a label on the PCs screen. */
    fun routeLabel(route: String): Int = when (route) {
        HostRegistry.ROUTE_WIFI -> R.string.hosts_route_wifi
        HostRegistry.ROUTE_ETHERNET -> R.string.hosts_route_ethernet
        HostRegistry.ROUTE_USB_ADB -> R.string.hosts_route_usb_adb
        HostRegistry.ROUTE_USB_TETHER -> R.string.hosts_route_usb_tether
        HostRegistry.ROUTE_USB_DIRECT -> R.string.hosts_route_usb_direct
        HostRegistry.ROUTE_NETWORK -> R.string.hosts_route_network
        else -> R.string.hosts_route_unknown
    }

    /** What to call [record]: the user's label, the PC's own name, or how it is reached. */
    fun title(context: Context, record: HostRegistry.Record): String =
        HostRegistry.displayName(record) ?: when {
            record.lastAddress == KnownHosts.USB_ACCESSORY -> context.getString(R.string.hosts_name_usb_direct)
            KnownHosts.isLoopback(record.lastAddress) -> context.getString(R.string.hosts_name_usb_adb)
            record.lastAddress.isNotBlank() -> record.lastAddress
            else -> context.getString(R.string.hosts_name_unknown)
        }

    /** One line saying whether this device is announced on the network, and if not, why. */
    fun discovery(context: Context, state: Discovery.State): String = when (state.reason) {
        Discovery.Reason.ANNOUNCED -> context.getString(R.string.discovery_announced, state.serviceName)
        Discovery.Reason.OFF -> context.getString(R.string.discovery_not_announced)
        Discovery.Reason.NOT_LISTENING -> context.getString(R.string.discovery_not_listening)
        Discovery.Reason.USB_CABLE -> context.getString(R.string.discovery_usb_cable)
        Discovery.Reason.NO_NETWORK -> context.getString(R.string.discovery_no_network)
        Discovery.Reason.STARTING -> context.getString(R.string.discovery_starting)
        Discovery.Reason.FAILED -> context.getString(R.string.discovery_failed, state.errorCode)
    }
}
