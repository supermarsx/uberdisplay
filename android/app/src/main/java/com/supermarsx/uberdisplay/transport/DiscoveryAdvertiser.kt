package com.supermarsx.uberdisplay.transport

import android.app.Application
import android.content.Context
import android.content.SharedPreferences
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.preference.PreferenceManager
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.sync.DeviceSync
import com.supermarsx.uberdisplay.ui.SessionUi

/**
 * Registers and removes the DNS-SD service that [Discovery] decides on, through Android's
 * `NsdManager`. The system does the announcing; registering needs no permission beyond
 * `INTERNET` and no multicast lock.
 *
 * While the setting is on, the inputs (listener, port, name, addresses) are looked at every
 * few seconds, so a network that comes or goes, a new name or a new port lead to a new
 * registration. While it is off nothing runs. One registration is in flight at a time: the
 * old one is removed and confirmed gone before the next is made, so the device never
 * collides with its own name. Everything here runs on the main thread.
 */
object DiscoveryAdvertiser {
    private const val TICK_MS = 3_000L

    /** How long to leave the system alone after it refused a registration. */
    private const val RETRY_MS = 15_000L

    /** A registration or removal the system never answered is given up after this long. */
    private const val STUCK_MS = 10_000L

    private const val CODE_EXCEPTION = -1
    private const val CODE_NO_ANSWER = -2

    private val handler = Handler(Looper.getMainLooper())
    private var app: Application? = null
    private lateinit var prefs: SharedPreferences
    private var nsd: NsdManager? = null

    /** What the live (or in-flight) registration was asked to announce. */
    private var current: Discovery.Advert? = null
    private var listener: NsdManager.RegistrationListener? = null
    private var registeredName = ""
    private var busy = false
    private var busySince = 0L
    private var failed: Discovery.Advert? = null
    private var failedAt = 0L
    private var failedCode = 0

    private val evaluateNow = Runnable { evaluate() }

    // Held in a field: SharedPreferences only keeps a weak reference to its listeners.
    private val prefListener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (key == null || key == Discovery.KEY_ENABLED || key == DeviceSync.KEY_NAME ||
            key.startsWith("connection_")
        ) {
            refresh()
        }
    }

    fun install(application: Application) {
        if (app != null) return
        app = application
        prefs = PreferenceManager.getDefaultSharedPreferences(application)
        nsd = application.getSystemService(Context.NSD_SERVICE) as? NsdManager
        prefs.registerOnSharedPreferenceChangeListener(prefListener)
        refresh()
    }

    /** Looks at the inputs again now. Safe from any thread, and before [install]. */
    fun refresh() {
        if (app == null) return
        handler.removeCallbacks(evaluateNow)
        handler.post(evaluateNow)
    }

    private fun inputs(context: Context): Discovery.Inputs {
        val settings = ConnectionSettings.load(prefs)
        val enabled = prefs.getBoolean(Discovery.KEY_ENABLED, false)
        // Addresses are only worth reading when they can matter.
        val network = if (!enabled) "" else {
            val reachable = SessionUi.addresses(context) +
                listOfNotNull(if (settings.usbTether) UsbTether.current()?.address else null)
            reachable.distinct().sorted().joinToString(",")
        }
        return Discovery.Inputs(
            enabled = enabled,
            listening = TransportStatus.tcpState == TransportStatus.State.LISTENING,
            usbMode = settings.usbMode,
            usbKind = settings.usbKind,
            port = TransportStatus.tcpPort,
            deviceIdHex = if (enabled) DeviceProtocol.hex(DeviceSync.deviceId()) else "",
            name = DeviceSync.deviceName(),
            model = listOfNotNull(android.os.Build.MANUFACTURER, android.os.Build.MODEL)
                .joinToString(" ").trim(),
            version = runCatching {
                context.packageManager.getPackageInfo(context.packageName, 0).versionName
            }.getOrNull().orEmpty(),
            network = network
        )
    }

    private fun evaluate() {
        val context = app ?: return
        handler.removeCallbacks(evaluateNow)
        val inputs = inputs(context)
        val wanted = Discovery.wanted(inputs)
        val now = SystemClock.elapsedRealtime()

        if (busy && now - busySince >= STUCK_MS) {
            Diagnostics.logError("discovery_no_answer")
            listener?.let { stale -> runCatching { nsd?.unregisterService(stale) } }
            fail(current, CODE_NO_ANSWER, now)
        }
        // A refusal is retried after a pause, or at once when something about it changed.
        if (failed != null && (failed != wanted || now - failedAt >= RETRY_MS)) failed = null

        if (!busy) {
            val target = if (failed != null) null else wanted
            when (Discovery.action(current, target)) {
                Discovery.Action.NONE -> Unit
                Discovery.Action.REGISTER -> register(target ?: return, now)
                // The new registration is made once this one is confirmed gone.
                Discovery.Action.UNREGISTER, Discovery.Action.REREGISTER -> unregister(now)
            }
        }

        val announced = !busy && current != null && current == wanted && registeredName.isNotEmpty()
        Discovery.state = when {
            announced -> Discovery.State(
                enabled = true, announced = true, reason = Discovery.Reason.ANNOUNCED,
                serviceName = registeredName, port = current?.port ?: 0
            )
            wanted == null -> Discovery.State(
                enabled = inputs.enabled, reason = Discovery.blocker(inputs) ?: Discovery.Reason.OFF
            )
            failed != null -> Discovery.State(
                enabled = true, reason = Discovery.Reason.FAILED, errorCode = failedCode
            )
            else -> Discovery.State(enabled = true, reason = Discovery.Reason.STARTING)
        }

        // Nothing to watch while the setting is off and nothing is registered.
        if (inputs.enabled || current != null || busy) handler.postDelayed(evaluateNow, TICK_MS)
    }

    private fun fail(advert: Discovery.Advert?, code: Int, now: Long) {
        busy = false
        listener = null
        current = null
        registeredName = ""
        failed = advert
        failedAt = now
        failedCode = code
    }

    private fun register(advert: Discovery.Advert, now: Long) {
        val manager = nsd
        if (manager == null) {
            fail(advert, CODE_EXCEPTION, now)
            return
        }
        val callbacks = Callbacks()
        try {
            val info = NsdServiceInfo().apply {
                serviceName = advert.serviceName
                serviceType = Discovery.SERVICE_TYPE
                port = advert.port
                for ((key, value) in advert.txt) setAttribute(key, value)
            }
            listener = callbacks
            current = advert
            registeredName = ""
            busy = true
            busySince = now
            manager.registerService(info, NsdManager.PROTOCOL_DNS_SD, callbacks)
            Diagnostics.logInfo("discovery_register port=${advert.port}")
        } catch (e: RuntimeException) {
            Diagnostics.logError("discovery_register_failed", e)
            fail(advert, CODE_EXCEPTION, now)
        }
    }

    private fun unregister(now: Long) {
        val callbacks = listener
        registeredName = ""
        if (callbacks == null) {
            current = null
            handler.post(evaluateNow)
            return
        }
        busy = true
        busySince = now
        try {
            nsd?.unregisterService(callbacks)
            Diagnostics.logInfo("discovery_unregister")
        } catch (e: RuntimeException) {
            // The system no longer knows this registration, so it is gone already.
            removed(callbacks)
        }
    }

    private fun removed(callbacks: NsdManager.RegistrationListener) {
        if (listener !== callbacks) return
        listener = null
        current = null
        registeredName = ""
        busy = false
        handler.post(evaluateNow)
    }

    /** The system answers on its own thread; everything is taken to the main thread. */
    private class Callbacks : NsdManager.RegistrationListener {
        override fun onServiceRegistered(serviceInfo: NsdServiceInfo) {
            // The system renames the service when the name is already taken on the network.
            val name = serviceInfo.serviceName.orEmpty()
            handler.post {
                if (listener !== this) return@post
                registeredName = name.ifEmpty { current?.serviceName.orEmpty() }
                busy = false
                Diagnostics.logInfo("discovery_registered renamed=${registeredName != current?.serviceName}")
                evaluate()
            }
        }

        override fun onRegistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
            handler.post {
                if (listener !== this) return@post
                Diagnostics.logError("discovery_registration_failed code=$errorCode")
                fail(current, errorCode, SystemClock.elapsedRealtime())
                evaluate()
            }
        }

        override fun onServiceUnregistered(serviceInfo: NsdServiceInfo) {
            handler.post { removed(this) }
        }

        override fun onUnregistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
            handler.post {
                Diagnostics.logError("discovery_unregistration_failed code=$errorCode")
                removed(this)
            }
        }
    }
}
