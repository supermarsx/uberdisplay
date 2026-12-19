package com.supermarsx.uberdisplay.transport

import android.content.Context
import android.content.Intent
import android.provider.Settings
import java.net.Inet4Address
import java.net.NetworkInterface

/**
 * USB tethering: the cable carries a network link and the PC dials the ordinary TCP listener
 * over it. An app cannot switch tethering on, so this only detects it and opens the system
 * screen where the user can.
 */
object UsbTether {
    /** One network interface as far as tethering detection cares. */
    data class Iface(val name: String, val up: Boolean, val ipv4: List<String>)

    /** The interface the tether runs on and the address the PC dials. */
    data class Active(val name: String, val address: String)

    private val PREFIXES = listOf("rndis", "ncm", "usb")

    /** True for the names Android gives a USB tether interface: rndis0, ncm0, usb0. */
    fun isTetherName(name: String): Boolean = PREFIXES.any { name.startsWith(it) }

    /**
     * The tether interface among [interfaces]: up, named like one, and holding an IPv4
     * address. RNDIS is preferred over NCM over a plain `usb` name; null when none is active.
     */
    fun select(interfaces: List<Iface>): Active? = interfaces
        .filter { it.up && isTetherName(it.name) }
        .mapNotNull { iface ->
            val address = iface.ipv4.firstOrNull { it.isNotBlank() && !it.startsWith("127.") }
            if (address == null) null else Active(iface.name, address)
        }
        .minWithOrNull(compareBy({ rank(it.name) }, { it.name }))

    private fun rank(name: String): Int = PREFIXES.indexOfFirst { name.startsWith(it) }

    /** The active tether interface of this tablet, if any. */
    fun current(): Active? = try {
        val found = ArrayList<Iface>()
        val all = NetworkInterface.getNetworkInterfaces()
        if (all != null) {
            for (nif in all) {
                if (nif.isLoopback) continue
                found.add(
                    Iface(
                        nif.name,
                        nif.isUp,
                        nif.inetAddresses.toList().filterIsInstance<Inet4Address>()
                            .mapNotNull { it.hostAddress }
                    )
                )
            }
        }
        select(found)
    } catch (_: Exception) {
        null
    }

    /**
     * Opens the system screen with the USB tethering switch, or the nearest one this device
     * has. False when nothing could be opened.
     */
    fun openSettings(context: Context): Boolean {
        val candidates = listOf(
            Intent().setClassName("com.android.settings", "com.android.settings.TetherSettings"),
            Intent("android.settings.TETHER_SETTINGS"),
            Intent(Settings.ACTION_WIRELESS_SETTINGS),
            Intent(Settings.ACTION_SETTINGS)
        )
        for (intent in candidates) {
            try {
                context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                return true
            } catch (_: RuntimeException) {
            }
        }
        return false
    }
}
