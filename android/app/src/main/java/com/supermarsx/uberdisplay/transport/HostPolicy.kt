package com.supermarsx.uberdisplay.transport

/** Decides, before a single packet is read, whether a connecting host may stay. */
object HostPolicy {
    enum class Decision { ALLOW, ASK, DENY }

    enum class NetKind { WIFI, ETHERNET, USB, LOOPBACK, OTHER }

    fun kindOf(interfaceName: String?, loopback: Boolean): NetKind = when {
        loopback -> NetKind.LOOPBACK
        interfaceName == null -> NetKind.OTHER
        interfaceName.startsWith("wlan") -> NetKind.WIFI
        interfaceName.startsWith("eth") -> NetKind.ETHERNET
        interfaceName.startsWith("rndis") || interfaceName.startsWith("usb") -> NetKind.USB
        else -> NetKind.OTHER
    }

    /**
     * Whether a connection that arrived on a [kind] interface fits the "listen on" setting.
     * Loopback is how `adb forward` (the USB path) arrives, so it is never filtered here.
     */
    fun networkAllows(setting: String, kind: NetKind): Boolean = when {
        kind == NetKind.LOOPBACK -> true
        setting == "wifi" -> kind == NetKind.WIFI
        setting == "ethernet" -> kind == NetKind.ETHERNET
        else -> true
    }

    fun decide(settings: ConnectionSettings, remote: String, loopback: Boolean): Decision =
        when (settings.allow) {
            "single" -> when {
                loopback && settings.usbMode -> Decision.ALLOW
                settings.singleHost.isNotEmpty() && remote == settings.singleHost -> Decision.ALLOW
                else -> Decision.DENY
            }
            "approved" -> if (remote in settings.approved) Decision.ALLOW else Decision.ASK
            else -> Decision.ALLOW
        }

    /** One address per line for display, according to the "listen on" setting. */
    fun selectAddresses(setting: String, all: List<Pair<NetKind, String>>): List<String> {
        val usable = all.filter { it.first != NetKind.LOOPBACK }
        val wanted = when (setting) {
            "wifi" -> usable.filter { it.first == NetKind.WIFI }
            "ethernet" -> usable.filter { it.first == NetKind.ETHERNET }
            "any" -> usable
            else -> usable.filter { it.first == NetKind.WIFI || it.first == NetKind.ETHERNET }
                .ifEmpty { usable }
        }
        return wanted.sortedBy { it.first.ordinal }.map { it.second }.distinct()
    }
}
