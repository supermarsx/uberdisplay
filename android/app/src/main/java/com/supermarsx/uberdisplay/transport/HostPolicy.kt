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
        UsbTether.isTetherName(interfaceName) -> NetKind.USB
        else -> NetKind.OTHER
    }

    /**
     * Whether a connection that arrived on a [kind] interface fits the "listen on" setting.
     * Loopback is how `adb forward` (the USB path) arrives, so it is never filtered here.
     */
    fun networkAllows(setting: String, kind: NetKind, usbTether: Boolean = false): Boolean = when {
        kind == NetKind.LOOPBACK -> true
        // With USB tethering chosen the cable's own network is the point, whatever "listen on" says.
        kind == NetKind.USB && usbTether -> true
        setting == "wifi" -> kind == NetKind.WIFI
        setting == "ethernet" -> kind == NetKind.ETHERNET
        else -> true
    }

    /**
     * [kind] is the interface the connection arrived on, when known. A PC on the cable is the
     * one PC that can be there: through `adb forward` it arrives on loopback, with USB
     * tethering on the tether interface.
     */
    fun decide(
        settings: ConnectionSettings,
        remote: String,
        loopback: Boolean,
        kind: NetKind? = null
    ): Decision =
        when {
            // A PC blocked on the PCs screen stays out in every mode, the cable included.
            blocked(settings, remote) -> Decision.DENY
            else -> decideAllowed(settings, remote, loopback, kind)
        }

    /** True when the user blocked the PC at [remote]. */
    fun blocked(settings: ConnectionSettings, remote: String): Boolean = remote in settings.blocked

    private fun decideAllowed(
        settings: ConnectionSettings,
        remote: String,
        loopback: Boolean,
        kind: NetKind?
    ): Decision =
        when (settings.allow) {
            "single" -> when {
                loopback && settings.usbMode -> Decision.ALLOW
                kind == NetKind.USB && settings.usbTether -> Decision.ALLOW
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
