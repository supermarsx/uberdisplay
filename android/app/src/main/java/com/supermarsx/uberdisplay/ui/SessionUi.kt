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

    /** How the cable is used when USB is chosen: debugging bridge, direct accessory or tethering. */
    fun usbKind(context: Context): String = settings(context).usbKind

    /** Stores the USB mode; Home and Settings both write it here and both read it back. */
    fun setUsbKind(context: Context, kind: String) {
        val prefs = prefs(context)
        val value = ConnectionSettings.usbKind(kind)
        if (prefs.getString(ConnectionSettings.KEY_USB_KIND, ConnectionSettings.USB_AUTO) != value) {
            prefs.edit().putString(ConnectionSettings.KEY_USB_KIND, value).apply()
        }
        // A running listener takes the new mode at once.
        AppServices.connectionController.configure(settings(context))
    }

    /**
     * The TCP listener runs in every mode (`adb forward` and tethering arrive on it) and
     * a host on the direct USB link sets the same "active" flag, so the link state only
     * ever depends on these two.
     */
    fun link(): Link = when {
        TransportStatus.tcpActive -> Link.LINKED
        TransportStatus.tcpState == TransportStatus.State.LISTENING -> Link.WAITING
        else -> Link.OFF
    }

    /** "Connected to Studio PC over Wi-Fi": the PC's name when known, else its address. */
    fun connectedText(context: Context): String = HostText.connected(context)

    /** [text] followed by which PC is connected, for the status line of a session screen. */
    fun withHost(context: Context, text: String): String {
        val host = HostText.connectedHost(context) ?: return text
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
        // Picks up a PC that opened the direct USB link while no screen was listening.
        com.supermarsx.uberdisplay.transport.AccessoryLink.refresh()
        com.supermarsx.uberdisplay.transport.DiscoveryAdvertiser.refresh()
    }

    /**
     * Called when a session screen goes out of view.
     */
    fun release(context: Context) {
        (context as? Activity)?.let { com.supermarsx.uberdisplay.power.BatterySaver.release(it) }
        handler.removeCallbacks(delayedStop)
        // Leaving the screen ends its pause; whether to keep listening is one decision for
        // the whole app (in front: yes), see ListenerLifecycle.
        paused = false
        ListenerLifecycle.schedule()
    }

    /** True while the user has paused listening on a session screen. */
    @Volatile
    var paused = false
        private set

    /** The session screen's Pause: nothing listens until [resume] or the screen is left. */
    fun pause() {
        paused = true
        stop()
    }

    fun resume(context: Context) {
        paused = false
        ensureStarted(context)
    }

    fun stop() {
        handler.removeCallbacks(delayedStop)
        AppServices.connectionController.stop()
        // Stops announcing this device on the network along with the listener.
        com.supermarsx.uberdisplay.transport.DiscoveryAdvertiser.refresh()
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
        // In Automatic, describe the path that is in effect.
        val kind = usbKind(context).let {
            if (it == ConnectionSettings.USB_AUTO && isUsbMode(context)) UsbStatus.gather(context).kind else it
        }
        return when {
            isUsbMode(context) && kind == ConnectionSettings.USB_ACCESSORY ->
                context.getString(R.string.keyboard_waiting_usb_direct)
            isUsbMode(context) && kind == ConnectionSettings.USB_TETHER -> {
                val tether = com.supermarsx.uberdisplay.transport.UsbTether.current()
                if (tether == null) {
                    context.getString(R.string.keyboard_waiting_usb_tether_off)
                } else {
                    context.getString(R.string.keyboard_waiting_usb_tether, tether.address, port(context))
                }
            }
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
        // The Battery settings can limit both of these; see BatteryPolicy.
        val battery = com.supermarsx.uberdisplay.power.BatterySaver.limits(activity)
        if (battery.keepAwake) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }

        // Before the lock is applied the screen still shows how the device is really held.
        noticeOrientationLock(
            activity,
            activity.resources.configuration.orientation ==
                android.content.res.Configuration.ORIENTATION_LANDSCAPE
        )
        activity.requestedOrientation = when (prefs.getString("display_orientation", "auto")) {
            "landscape" -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
            "landscape_reverse" -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
            "portrait" -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
            "portrait_reverse" -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT
            else -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        }
        applyRefreshRate(activity, battery.maxRefreshHz)
        // Starts (or, with the saver off, cancels) the wait before an idle screen is dimmed.
        com.supermarsx.uberdisplay.power.BatterySaver.userActive(activity)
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

    /**
     * Makes [button] the Rotate control of a session screen: it always says which mode is
     * in effect, a tap opens the chooser, and a long press goes straight back to following
     * the device.
     */
    fun bindRotate(activity: Activity, button: View) {
        rotateButtons[activity] = button
        updateRotateLabel(activity)
        button.setOnClickListener { rotate(activity) }
        button.setOnLongClickListener {
            setOrientation(activity, OrientationMode.AUTO)
            true
        }
    }

    private val rotateButtons = java.util.WeakHashMap<Activity, View>()
    private val orientationChecked = java.util.WeakHashMap<Activity, Boolean>()

    private fun updateRotateLabel(activity: Activity) {
        val button = rotateButtons[activity] ?: return
        val value = prefs(activity).getString(OrientationMode.KEY, OrientationMode.AUTO)
        val label = activity.getString(OrientationMode.buttonText(value))
        (button as? android.widget.TextView)?.text = label
        button.contentDescription = activity.getString(OrientationMode.statusText(value))
    }

    /** Stores the orientation mode and applies it to [activity] at once. */
    fun setOrientation(activity: Activity, value: String) {
        val next = OrientationMode.normalize(value)
        prefs(activity).edit().putString(OrientationMode.KEY, next).apply()
        applyDisplayPrefs(activity)
        updateRotateLabel(activity)
        rotateToast?.cancel()
        rotateToast = android.widget.Toast.makeText(
            activity.applicationContext, OrientationMode.statusText(next), android.widget.Toast.LENGTH_SHORT
        ).also { it.show() }
    }

    /** The Rotate chooser: every mode by name, the current one marked. */
    fun rotate(activity: Activity) {
        val current = OrientationMode.normalize(prefs(activity).getString(OrientationMode.KEY, null))
        val entries = activity.resources.getStringArray(R.array.orientation_entries)
        com.google.android.material.dialog.MaterialAlertDialogBuilder(activity)
            .setTitle(OrientationMode.statusText(current))
            .setSingleChoiceItems(entries, OrientationMode.VALUES.indexOf(current)) { dialog, which ->
                OrientationMode.VALUES.getOrNull(which)?.let { setOrientation(activity, it) }
                dialog.dismiss()
            }
            .setNegativeButton(android.R.string.cancel, null)
            .apply {
                // One tap back to automatic whenever a lock is in effect.
                if (OrientationMode.isLocked(current)) {
                    setNeutralButton(R.string.orientation_follow_action) { _, _ ->
                        setOrientation(activity, OrientationMode.AUTO)
                    }
                }
            }
            .show()
    }

    /**
     * Once per screen: says so when the screen is locked one way while the device is held
     * the other, with one tap back to following the device. [landscapeNow] is how the
     * device was held before the lock was applied.
     */
    private fun noticeOrientationLock(activity: Activity, landscapeNow: Boolean) {
        if (orientationChecked.put(activity, true) != null) return
        val value = prefs(activity).getString(OrientationMode.KEY, null)
        if (!OrientationMode.mismatch(value, landscapeNow)) return
        val root = activity.findViewById<View>(android.R.id.content) ?: return
        com.google.android.material.snackbar.Snackbar
            .make(root, OrientationMode.mismatchText(value), ORIENTATION_NOTICE_MS)
            .setAction(R.string.orientation_follow_action) { setOrientation(activity, OrientationMode.AUTO) }
            .show()
    }

    private const val ORIENTATION_NOTICE_MS = 8_000

    private var rotateToast: android.widget.Toast? = null

    /**
     * Asks the display for the rate chosen in Display settings at the current resolution:
     * its fastest mode by default (whatever that is: 120, 144, 240 Hz or more), the chosen
     * one otherwise, and never more than [capHz] while the battery saver limits it.
     */
    private fun applyRefreshRate(activity: Activity, capHz: Int? = null) {
        val prefs = prefs(activity)
        RefreshSetting.migrate(prefs)
        RefreshSetting.apply(activity, RefreshSetting.choice(prefs), capHz)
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
