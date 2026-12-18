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

    /** `adb forward` (the USB path) arrives from the tablet itself. */
    fun isLoopback(address: String): Boolean =
        address.startsWith("127.") || address == "::1" || address == "0:0:0:0:0:0:0:1"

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

    fun load(prefs: SharedPreferences): List<Host> = decode(prefs.getString(KEY, null))

    fun remember(prefs: SharedPreferences, address: String, nowMs: Long) {
        prefs.edit().putString(KEY, encode(record(load(prefs), address, nowMs))).apply()
    }

    fun forget(prefs: SharedPreferences) {
        prefs.edit().remove(KEY).apply()
    }
}
