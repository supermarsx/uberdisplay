package com.supermarsx.uberdisplay.ui

import android.app.Activity
import android.content.Context
import android.content.SharedPreferences
import android.content.pm.ActivityInfo
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.WindowManager
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.preference.PreferenceManager
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.transport.ClientDisplay
import com.supermarsx.uberdisplay.transport.ConnectionSettings
import com.supermarsx.uberdisplay.transport.HostPolicy
import com.supermarsx.uberdisplay.transport.TransportStatus
import java.net.Inet4Address
import java.net.NetworkInterface

/** Shared session plumbing for the screens that talk to the host. */
object SessionUi {
    enum class Link {
        /** Nothing is listening. */
        OFF,

        /** Listening, but no host has connected yet. */
        WAITING,

        /** A host socket is open. */
        LINKED
    }

    fun prefs(context: Context): SharedPreferences =
        PreferenceManager.getDefaultSharedPreferences(context)

    fun isUsbMode(context: Context): Boolean =
        prefs(context).getString("connection_mode", "tcp") == "aoap"

    /**
     * USB sessions also arrive on the TCP listener (through `adb forward`), so the link
     * state only ever depends on that listener.
     */
    fun link(): Link = when {
        TransportStatus.tcpActive -> Link.LINKED
        TransportStatus.tcpState == TransportStatus.State.LISTENING -> Link.WAITING
        else -> Link.OFF
    }

    /** "Connected to 192.168.1.20": the protocol has no host name, so the address is shown. */
    fun connectedText(context: Context): String {
        val address = TransportStatus.lastHostAddress
        return when {
            address.isEmpty() || address == "?" -> context.getString(R.string.link_connected)
            com.supermarsx.uberdisplay.transport.KnownHosts.isLoopback(address) ->
                context.getString(R.string.link_connected_usb)
            else -> context.getString(R.string.link_connected_to, address)
        }
    }

    /** [text] followed by which PC is connected, for the status line of a session screen. */
    fun withHost(context: Context, text: String): String {
        val address = TransportStatus.lastHostAddress
        if (address.isEmpty() || address == "?") return text
        val host = if (com.supermarsx.uberdisplay.transport.KnownHosts.isLoopback(address)) {
            context.getString(R.string.host_usb)
        } else {
            address
        }
        return context.getString(R.string.link_with_host, text, host)
    }

    fun settings(context: Context): ConnectionSettings = ConnectionSettings.load(prefs(context))

    /** The port the tablet listens on, as set on the Connection tab. */
    fun port(context: Context): Int = settings(context).port

    private val handler by lazy { Handler(Looper.getMainLooper()) }
    private val delayedStop = Runnable { stop() }

    /** Starts listening for the host unless it already is. Both modes listen on TCP. */
    fun ensureStarted(context: Context) {
        handler.removeCallbacks(delayedStop)
        val controller = AppServices.connectionController
        controller.configure(settings(context))
        if (link() == Link.OFF) {
            if (isUsbMode(context)) controller.startAoap() else controller.startTcp()
        }
        controller.markConnected()
    }

    /**
     * Called when a session screen goes out of view. Depending on the Connection settings
     * the listener keeps running, stops after a grace period, or stops now.
     */
    fun release(context: Context) {
        val prefs = prefs(context)
        handler.removeCallbacks(delayedStop)
        if (prefs.getBoolean("connection_auto_listen", false)) return
        val graceSec = prefs.getString("connection_grace", "0")?.toIntOrNull() ?: 0
        if (graceSec > 0) handler.postDelayed(delayedStop, graceSec * 1000L) else stop()
    }

    fun stop() {
        handler.removeCallbacks(delayedStop)
        AppServices.connectionController.stop()
    }

    /** Stops and starts the listener so a new port takes effect. False if it was not running. */
    fun restart(context: Context): Boolean {
        if (link() == Link.OFF) return false
        stop()
        ensureStarted(context)
        return true
    }

    fun linkColor(link: Link): Int = when (link) {
        Link.OFF -> R.color.ud_muted
        Link.WAITING -> R.color.ud_warn
        Link.LINKED -> R.color.ud_ok
    }

    /** Every IPv4 address this tablet has, with the kind of interface it belongs to. */
    private fun allAddresses(): List<Pair<HostPolicy.NetKind, String>> {
        val found = mutableListOf<Pair<HostPolicy.NetKind, String>>()
        try {
            val interfaces = NetworkInterface.getNetworkInterfaces() ?: return found
            for (nif in interfaces) {
                if (!nif.isUp || nif.isLoopback) continue
                val kind = HostPolicy.kindOf(nif.name, false)
                for (address in nif.inetAddresses) {
                    if (address is Inet4Address && !address.isLoopbackAddress) {
                        found.add(kind to (address.hostAddress ?: continue))
                    }
                }
            }
        } catch (_: Exception) {
        }
        return found
    }

    /** The addresses a PC can use, filtered by the "listen on" setting. May be empty. */
    fun addresses(context: Context): List<String> =
        HostPolicy.selectAddresses(settings(context).network, allAddresses())

    /** First usable IPv4 address, preferring Wi-Fi and Ethernet over anything else. */
    fun localAddress(): String? = HostPolicy.selectAddresses("auto", allAddresses()).firstOrNull()

    /** How a waiting screen should describe reaching this tablet. */
    fun waitingText(context: Context): String {
        val addresses = addresses(context)
        return when {
            isUsbMode(context) -> context.getString(R.string.keyboard_waiting_usb)
            addresses.isEmpty() -> context.getString(R.string.keyboard_waiting_none)
            else -> context.getString(
                R.string.keyboard_waiting_wifi,
                addresses.joinToString(context.getString(R.string.address_or)),
                port(context)
            )
        }
    }

    /** Applies the Display settings (awake, fullscreen, orientation) to a session screen. */
    fun applyDisplayPrefs(activity: Activity) {
        val prefs = prefs(activity)
        val window = activity.window
        if (prefs.getBoolean("display_keep_awake", true)) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }

        activity.requestedOrientation = when (prefs.getString("display_orientation", "auto")) {
            "landscape" -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
            "landscape_reverse" -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
            "portrait" -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
            "portrait_reverse" -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT
            else -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        }
        applyRefreshRate(activity, prefs.getBoolean("display_hfr", true))
        trackRefreshRate(activity)

        val fullscreen = prefs.getBoolean("display_fullscreen", true)
        WindowCompat.setDecorFitsSystemWindows(window, !fullscreen)
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        if (fullscreen) {
            controller.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsetsCompat.Type.systemBars())
        } else {
            controller.show(WindowInsetsCompat.Type.systemBars())
        }
    }

    /**
     * The orientation the Rotate button moves to. From "follow the tablet" it skips the
     * orientation the tablet is already in, so the first tap always turns the picture.
     */
    fun nextOrientation(current: String?, landscapeNow: Boolean): String {
        val order = listOf("auto", "landscape", "portrait", "landscape_reverse", "portrait_reverse")
        val index = order.indexOf(current).coerceAtLeast(0)
        if (index == 0) return if (landscapeNow) "portrait" else "landscape"
        return order[(index + 1) % order.size]
    }

    /** Steps through the fixed orientations and back to following the tablet. */
    fun rotate(activity: Activity) {
        val prefs = prefs(activity)
        val landscape = activity.resources.configuration.orientation ==
            android.content.res.Configuration.ORIENTATION_LANDSCAPE
        val next = nextOrientation(prefs.getString("display_orientation", "auto"), landscape)
        prefs.edit().putString("display_orientation", next).apply()
        applyDisplayPrefs(activity)
        // "Follow the tablet" looks the same as before, so say where the cycle is.
        val values = activity.resources.getStringArray(R.array.orientation_values)
        val entries = activity.resources.getStringArray(R.array.orientation_entries)
        entries.getOrNull(values.indexOf(next))?.let { label ->
            rotateToast?.cancel()
            rotateToast = android.widget.Toast.makeText(
                activity.applicationContext, label, android.widget.Toast.LENGTH_SHORT
            ).also { it.show() }
        }
    }

    private var rotateToast: android.widget.Toast? = null

    /** Asks for the panel's fastest mode at the current resolution (120 Hz where available). */
    private fun applyRefreshRate(activity: Activity, highRefresh: Boolean) {
        if (android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.M) return
        val window = activity.window
        val display = window.decorView.display ?: return
        val current = display.mode
        val target = if (!highRefresh) 0 else display.supportedModes
            .filter { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight }
            .maxByOrNull { it.refreshRate }?.modeId ?: 0
        val attributes = window.attributes
        if (attributes.preferredDisplayModeId != target) {
            attributes.preferredDisplayModeId = target
            window.attributes = attributes
        }
    }

    private var trackedDisplayId = android.view.Display.DEFAULT_DISPLAY
    private var displayListener: android.hardware.display.DisplayManager.DisplayListener? = null

    /**
     * Records the refresh rate the display really runs at for the host (sent with the
     * tablet's capabilities). A requested mode switch lands a moment after it is asked for,
     * so the display is watched rather than read once.
     */
    fun trackRefreshRate(context: Context) {
        val manager = context.applicationContext
            .getSystemService(Context.DISPLAY_SERVICE) as? android.hardware.display.DisplayManager ?: return
        (context as? Activity)?.window?.decorView?.display?.let { trackedDisplayId = it.displayId }
        manager.getDisplay(trackedDisplayId)?.let { ClientDisplay.update(it.refreshRate) }
        if (displayListener != null) return
        val listener = object : android.hardware.display.DisplayManager.DisplayListener {
            override fun onDisplayAdded(displayId: Int) = Unit

            override fun onDisplayRemoved(displayId: Int) = Unit

            override fun onDisplayChanged(displayId: Int) {
                if (displayId != trackedDisplayId) return
                manager.getDisplay(displayId)?.let { ClientDisplay.update(it.refreshRate) }
            }
        }
        displayListener = listener
        manager.registerDisplayListener(listener, handler)
    }

    fun setDot(dot: View, link: Link) {
        dot.backgroundTintList = android.content.res.ColorStateList.valueOf(
            androidx.core.content.ContextCompat.getColor(dot.context, linkColor(link))
        )
    }
}
