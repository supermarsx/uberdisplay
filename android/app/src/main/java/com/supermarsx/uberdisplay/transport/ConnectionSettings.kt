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
    /** True when the user picked USB, where the host arrives through `adb forward`. */
    val usbMode: Boolean = false,
    val noDelay: Boolean = true,
    val keepAlive: Boolean = true,
    val sendPollMs: Int = DEFAULT_SEND_POLL_MS,
    /** Seconds of silence from the host before it is dropped; 0 means never. */
    val idleTimeoutSec: Int = 0
) {
    companion object {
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
            usbMode = prefs.getString("connection_mode", "tcp") == "aoap",
            noDelay = prefs.getBoolean("connection_no_delay", true),
            keepAlive = prefs.getBoolean("connection_keep_alive", true),
            sendPollMs = (prefs.getString("connection_send_poll", null)?.toIntOrNull()
                ?: DEFAULT_SEND_POLL_MS).coerceIn(1, 50),
            idleTimeoutSec = (prefs.getString("connection_idle_timeout", null)?.toIntOrNull() ?: 0)
                .coerceAtLeast(0)
        )
    }
}
