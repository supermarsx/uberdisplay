package com.supermarsx.uberdisplay.transport

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.provider.Settings
import java.net.Inet4Address
import java.net.NetworkInterface

/**
 * USB tethering: the cable carries a network link and the PC dials the ordinary TCP listener
 * over it. An app cannot switch tethering on, so this only detects it and opens the system
 * screen where the user can (or asks the root module, when it offers that; see [RootTether]).
 *
 * Detection reads the network interfaces (`rndis*`, `ncm*`, `usb*`, up, with an IPv4
 * address), helped by the system's sticky "tether state changed" broadcast, which names the
 * tethered interfaces on devices that still send it to apps. `TetheringManager` and its
 * callbacks are system APIs that apps cannot use, so they are not read.
 */
object UsbTether {
    /** One network interface as far as tethering detection cares. */
    data class Iface(
        val name: String,
        val up: Boolean,
        val ipv4: List<String>,
        /** The broadcast address of each IPv4 address, in the same order; may be shorter. */
        val broadcasts: List<String> = emptyList()
    )

    /** The interface the tether runs on, the address the PC dials, and its broadcast address. */
    data class Active(val name: String, val address: String, val broadcast: String? = null)

    private val PREFIXES = listOf("rndis", "ncm", "usb")

    /** The sticky broadcast that lists the tethered interfaces (`TetheringManager`'s, hidden). */
    const val ACTION_TETHER_STATE_CHANGED = "android.net.conn.TETHER_STATE_CHANGED"

    /** Its extra with the names of the interfaces that are tethered now. */
    const val EXTRA_ACTIVE_TETHER = "tetherArray"

    /** True for the names Android gives a USB tether interface: rndis0, ncm0, usb0. */
    fun isTetherName(name: String): Boolean = PREFIXES.any { name.startsWith(it) }

    /**
     * The tether interface among [interfaces]: up, named like one (or named by the system as
     * tethered in [tethered]), and holding an IPv4 address. An interface the system names
     * comes first; then RNDIS over NCM over a plain `usb` name. Null when none is active.
     */
    fun select(interfaces: List<Iface>, tethered: Set<String> = emptySet()): Active? = interfaces
        .filter { it.up && (isTetherName(it.name) || it.name in tethered) && !isWifiName(it.name) }
        .mapNotNull { iface ->
            val at = iface.ipv4.indexOfFirst { it.isNotBlank() && !it.startsWith("127.") }
            if (at < 0) null else Active(iface.name, iface.ipv4[at], iface.broadcasts.getOrNull(at)?.ifBlank { null })
        }
        .minWithOrNull(compareBy({ if (it.name in tethered) -1 else rank(it.name) }, { it.name }))

    /** Wi-Fi hotspot and Wi-Fi Direct interfaces are tethered too, but not over the cable. */
    private fun isWifiName(name: String): Boolean =
        name.startsWith("wlan") || name.startsWith("swlan") || name.startsWith("ap") || name.startsWith("p2p")

    private fun rank(name: String): Int = PREFIXES.indexOfFirst { name.startsWith(it) }.let { if (it < 0) PREFIXES.size else it }

    /**
     * The interface names in the tether broadcast's extra, as delivered (a list of strings or
     * an array); empty for anything else.
     */
    fun tetheredNames(extra: Any?): Set<String> = when (extra) {
        is Array<*> -> extra.filterIsInstance<String>().filter { it.isNotBlank() }.toSet()
        is Collection<*> -> extra.filterIsInstance<String>().filter { it.isNotBlank() }.toSet()
        else -> emptySet()
    }

    /** The interfaces the system last said are tethered; empty when it does not tell apps. */
    fun systemTethered(context: Context?): Set<String> {
        if (context == null) return emptySet()
        return try {
            val sticky: Intent? = context.applicationContext.registerReceiver(null, IntentFilter(ACTION_TETHER_STATE_CHANGED))
            @Suppress("DEPRECATION")
            tetheredNames(sticky?.extras?.get(EXTRA_ACTIVE_TETHER))
        } catch (_: RuntimeException) {
            emptySet()
        }
    }

    /** The active tether interface of this device, if any. */
    fun current(context: Context? = null): Active? = try {
        val found = ArrayList<Iface>()
        val all = NetworkInterface.getNetworkInterfaces()
        if (all != null) {
            for (nif in all) {
                if (nif.isLoopback) continue
                val v4 = nif.interfaceAddresses.filter { it.address is Inet4Address }
                found.add(
                    Iface(
                        nif.name,
                        nif.isUp,
                        v4.mapNotNull { it.address.hostAddress },
                        v4.map { it.broadcast?.hostAddress.orEmpty() }
                    )
                )
            }
        }
        select(found, systemTethered(context))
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
