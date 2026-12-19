package com.supermarsx.uberdisplay.transport

import android.content.SharedPreferences
import android.net.LocalSocket
import android.net.LocalSocketAddress
import java.io.BufferedReader
import java.io.InputStreamReader

/**
 * "Turn on USB tethering" through the optional root module (magisk/uberdisplay-root, IPC.md
 * `TETHER USB ON|OFF`). Offered only when all of these hold: the person switched on "Use root
 * module" (`use_root_module`), the module answers its handshake, and its capabilities include
 * [CAP_USB_TETHER]. Without the module the app can only open the system's tethering screen.
 */
object RootTether {
    const val SOCKET_PATH = "/data/local/tmp/uberdisplay/root.sock"
    const val KEY_USE_ROOT = "use_root_module"

    /** Capability bit of the root module: it can switch USB tethering on and off. */
    const val CAP_USB_TETHER = 0x00000010L

    /** Whether the action may be offered: the setting is on and the module says it can. */
    fun offered(useRoot: Boolean, handshakeOk: Boolean, caps: Long): Boolean =
        useRoot && handshakeOk && (caps and CAP_USB_TETHER) != 0L

    fun offered(prefs: SharedPreferences, handshakeOk: Boolean, caps: Long): Boolean =
        offered(prefs.getBoolean(KEY_USE_ROOT, false), handshakeOk, caps)

    /** The request line for [on]. */
    fun command(on: Boolean): String = if (on) "TETHER USB ON\n" else "TETHER USB OFF\n"

    /** The outcome of the answer line: null when it worked, else what the module said. */
    fun parseReply(line: String?): String? {
        val text = line?.trim().orEmpty()
        return when {
            text == "OK" || text.startsWith("OK ") -> null
            text.startsWith("ERR ") -> text.removePrefix("ERR ").take(200).ifBlank { "refused" }
            text.isEmpty() -> "no answer"
            else -> "unexpected answer"
        }
    }

    /** Asks the module to switch USB tethering [on] or off. Blocking: never on the main thread. */
    fun request(on: Boolean): String? = try {
        LocalSocket().use { socket ->
            socket.soTimeout = 5_000
            socket.connect(LocalSocketAddress(SOCKET_PATH, LocalSocketAddress.Namespace.FILESYSTEM))
            val output = socket.outputStream
            val input = BufferedReader(InputStreamReader(socket.inputStream))
            output.write("HELLO 1\n".toByteArray())
            output.flush()
            val hello = input.readLine().orEmpty()
            if (!hello.startsWith("OK")) {
                "no handshake"
            } else {
                output.write(command(on).toByteArray())
                output.write("BYE\n".toByteArray())
                output.flush()
                parseReply(input.readLine())
            }
        }
    } catch (e: Exception) {
        e.message ?: e.javaClass.simpleName
    }
}
