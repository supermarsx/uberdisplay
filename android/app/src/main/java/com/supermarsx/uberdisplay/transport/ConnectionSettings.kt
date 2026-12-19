package com.supermarsx.uberdisplay.transport

import android.content.SharedPreferences
import com.supermarsx.uberdisplay.protocol.ProtocolConstants

/** Everything on the Connection settings tab that the listener needs, as plain values. */
data class ConnectionSettings(
    val port: Int = ProtocolConstants.DEFAULT_TCP_PORT,
    /** auto, wifi, ethernet or any. */
    val network: String = "auto",
    /** anyone, approved or single. */
    val allow: String = "anyone",
    val singleHost: String = "",
    val approved: Set<String> = emptySet(),
    /** Addresses the user blocked on the PCs screen; turned away whatever [allow] says. */
    val blocked: Set<String> = emptySet(),
    /** True when the user picked USB, where the host arrives through `adb forward`. */
    val usbMode: Boolean = false,
    /** How the cable is used when [usbMode] is on: [USB_AUTO], [USB_ADB], [USB_ACCESSORY] or [USB_TETHER]. */
    val usbKind: String = USB_AUTO,
    val noDelay: Boolean = true,
    val keepAlive: Boolean = true,
    val sendPollMs: Int = DEFAULT_SEND_POLL_MS,
    /** Seconds of silence from the host before it is dropped; 0 means never. */
    val idleTimeoutSec: Int = 0
) {
    /** The host opens this tablet as a USB accessory; no debugging, no network. */
    val usbAccessory: Boolean get() = usbMode && (usbKind == USB_ACCESSORY || usbKind == USB_AUTO)

    /** The cable carries a network link (USB tethering) and the host dials over it. */
    val usbTether: Boolean get() = usbMode && (usbKind == USB_TETHER || usbKind == USB_AUTO)

    companion object {
        /** Every USB path at once; the best one available is used. See [UsbAuto]. */
        const val USB_AUTO = "auto"
        const val USB_ADB = "adb"
        const val USB_ACCESSORY = "accessory"
        const val USB_TETHER = "tether"
        const val KEY_USB_KIND = "connection_usb_mode"

        fun usbKind(value: String?): String = when (value) {
            USB_ADB, USB_ACCESSORY, USB_TETHER -> value
            else -> USB_AUTO
        }

        /**
         * Which version of the USB mode setting the stored value was written under. Below
         * [USB_KIND_VERSION] a stored `adb` is the old default (written by the settings screen
         * or by the first-run migration), not a choice.
         */
        const val KEY_USB_KIND_VERSION = "connection_usb_mode_version"
        const val USB_KIND_VERSION = 2

        /**
         * The USB mode to keep after reading [stored] under [version]: `null` means remove the
         * value (Automatic). Version [USB_KIND_VERSION] and later keep every value: they were
         * chosen by the person. Older `adb` becomes Automatic; other older choices stay.
         */
        fun migrateUsbKind(stored: String?, version: Int): String? = when {
            version >= USB_KIND_VERSION -> stored
            stored == null || stored == USB_ADB || stored == USB_AUTO -> null
            else -> usbKind(stored)
        }

        const val DEFAULT_SEND_POLL_MS = 4
        const val MIN_PORT = 1024
        const val MAX_PORT = 65535
        const val KEY_PORT = "connection_port"
        const val KEY_APPROVED = "connection_approved_hosts"

        /** Returns the port when [text] is a whole number an app may listen on, else null. */
        fun parsePort(text: String?): Int? {
            val port = text?.trim()?.toIntOrNull() ?: return null
            return if (port in MIN_PORT..MAX_PORT) port else null
        }

        /** True for a dotted IPv4 address such as 192.168.1.20. */
        fun isIpv4(text: String?): Boolean {
            val parts = text?.trim()?.split('.') ?: return false
            return parts.size == 4 && parts.all { part ->
                part.isNotEmpty() && part.length <= 3 && part.all(Char::isDigit) && part.toInt() <= 255
            }
        }

        fun load(prefs: SharedPreferences): ConnectionSettings = ConnectionSettings(
            port = parsePort(prefs.getString(KEY_PORT, null)) ?: ProtocolConstants.DEFAULT_TCP_PORT,
            network = prefs.getString("connection_network", "auto") ?: "auto",
            allow = prefs.getString("connection_allow", "anyone") ?: "anyone",
            singleHost = prefs.getString("connection_single_host", "")?.trim().orEmpty(),
            approved = prefs.getStringSet(KEY_APPROVED, emptySet())?.toSet() ?: emptySet(),
            blocked = HostRegistry.blockedAddresses(
                HostRegistry.decode(prefs.getString(HostRegistry.KEY, null))
            ),
            usbMode = prefs.getString("connection_mode", "tcp") == "aoap",
            usbKind = usbKind(prefs.getString(KEY_USB_KIND, USB_AUTO)),
            noDelay = prefs.getBoolean("connection_no_delay", true),
            keepAlive = prefs.getBoolean("connection_keep_alive", true),
            sendPollMs = (prefs.getString("connection_send_poll", null)?.toIntOrNull()
                ?: DEFAULT_SEND_POLL_MS).coerceIn(1, 50),
            idleTimeoutSec = (prefs.getString("connection_idle_timeout", null)?.toIntOrNull() ?: 0)
                .coerceAtLeast(0)
        )
    }
}
