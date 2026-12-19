package com.supermarsx.uberdisplay.pairing

import android.content.Context
import android.os.Build
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.sync.DeviceSync
import com.supermarsx.uberdisplay.transport.HostRegistry
import com.supermarsx.uberdisplay.ui.SessionUi

/** Connects the pairing exchange to the app: who this device is, and what a pairing changes. */
object Pairing {
    /** What [complete] did, for the screen to report. */
    class Completed(
        /** False when the key could not be written; nothing else was changed then. */
        val stored: Boolean,
        /** The connection type was USB and is now Wi-Fi. */
        val switchedToWifi: Boolean = false,
        /** Set when "only one PC" is on and names another PC: that address, which still blocks this one. */
        val blockedBySingleHost: String? = null
    )

    fun identity(context: Context): DeviceIdentity {
        val version = try {
            context.packageManager.getPackageInfo(context.packageName, 0).versionName
        } catch (_: Exception) {
            null
        }
        return DeviceIdentity(
            deviceId = DeviceProtocol.hex(DeviceSync.deviceId()),
            name = DeviceSync.deviceName(),
            model = Build.MODEL.orEmpty(),
            appVersion = version.orEmpty(),
            port = SessionUi.port(context),
            addresses = SessionUi.addresses(context)
        )
    }

    /**
     * Keeps the key, marks the PC as paired and allowed, and makes sure this device is
     * listening on the network so the PC can connect straight away. Main thread only.
     */
    fun complete(context: Context, paired: PairingClient.Outcome.Paired): Completed {
        val hostId = paired.hostId.lowercase()
        if (!PairKeyStore.of(context).put(hostId, paired.pairKey)) return Completed(stored = false)

        val prefs = SessionUi.prefs(context)
        HostRegistry.markPaired(
            prefs, hostId, paired.hostName, paired.address.ifEmpty { null }, System.currentTimeMillis()
        )

        // The PC dials over the network, so the connection type follows.
        val wasUsb = SessionUi.isUsbMode(context)
        if (wasUsb) {
            prefs.edit().putString("connection_mode", "tcp").apply()
            SessionUi.restart(context)
        }
        SessionUi.ensureStarted(context)

        val settings = SessionUi.settings(context)
        val blocked = settings.singleHost.takeIf {
            settings.allow == "single" && paired.address.isNotEmpty() && it != paired.address
        }
        return Completed(stored = true, switchedToWifi = wasUsb, blockedBySingleHost = blocked)
    }
}
