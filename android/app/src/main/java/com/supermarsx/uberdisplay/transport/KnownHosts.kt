package com.supermarsx.uberdisplay.transport

import android.content.SharedPreferences

/**
 * The PCs that have connected to this tablet: last address and when. The protocol carries no
 * host name, so the address is what tells them apart.
 */
object KnownHosts {
    data class Host(val address: String, val lastConnectedMs: Long)

    const val KEY = "hosts_seen"
    const val MAX_HOSTS = 12

    /** What a host on the direct USB accessory link is recorded as; it has no address. */
    const val USB_ACCESSORY = "usb-accessory"

    /**
     * True for a host on the cable: `adb forward` arrives from the tablet itself, and the
     * accessory link has no address at all.
     */
    fun isLoopback(address: String): Boolean =
        address.startsWith("127.") || address == "::1" || address == "0:0:0:0:0:0:0:1" ||
            address == USB_ACCESSORY

    /** One host per line, `address<TAB>milliseconds`; lines that do not fit are dropped. */
    fun decode(raw: String?): List<Host> = raw.orEmpty().lines().mapNotNull { line ->
        val parts = line.split('\t')
        val at = parts.getOrNull(1)?.toLongOrNull()
        if (parts.size != 2 || parts[0].isBlank() || at == null) null else Host(parts[0], at)
    }

    fun encode(hosts: List<Host>): String =
        hosts.joinToString("\n") { it.address + "\t" + it.lastConnectedMs }

    /** [hosts] with [address] connected at [nowMs], newest first and at most [MAX_HOSTS] long. */
    fun record(hosts: List<Host>, address: String, nowMs: Long): List<Host> {
        if (address.isBlank() || address == "?") return hosts
        val rest = hosts.filter { it.address != address }
        return (listOf(Host(address, nowMs)) + rest)
            .sortedByDescending { it.lastConnectedMs }
            .take(MAX_HOSTS)
    }

    // The list itself now lives in [HostRegistry], which keeps more about each PC under the
    // same key; these remain for callers that only want addresses and times.

    fun load(prefs: SharedPreferences): List<Host> = HostRegistry.load(prefs)
        .filter { it.lastAddress.isNotBlank() && it.lastConnectedMs > 0 }
        .map { Host(it.lastAddress, it.lastConnectedMs) }

    fun remember(prefs: SharedPreferences, address: String, nowMs: Long) {
        HostRegistry.recordConnection(prefs, address, "", nowMs)
    }

    fun forget(prefs: SharedPreferences) {
        HostRegistry.forgetAll(prefs)
    }
}
