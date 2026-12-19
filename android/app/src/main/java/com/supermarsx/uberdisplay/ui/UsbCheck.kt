package com.supermarsx.uberdisplay.ui

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.provider.Settings
import com.supermarsx.uberdisplay.R

/**
 * What the tablet needs for the USB path: the host reaches it with `adb forward`, so USB
 * debugging must be on and a data cable plugged in.
 */
object UsbCheck {
    /**
     * Whether USB debugging is on. No single source is reliable on every device (some hide
     * the setting from apps), so this asks several and believes any that says yes: the
     * system setting, the USB function list, the debugging service, and the USB state
     * broadcast. None of them needs a permission.
     */
    fun debuggingEnabled(context: Context): Boolean {
        val setting = try {
            Settings.Global.getInt(context.contentResolver, Settings.Global.ADB_ENABLED, 0) == 1
        } catch (_: RuntimeException) {
            false
        }
        if (setting) return true
        if (usbFunctions().contains("adb")) return true
        if (systemProperty("init.svc.adbd") == "running") return true
        return usbState(context)?.getBooleanExtra("adb", false) == true
    }

    /** Each source [debuggingEnabled] asks, on its own. */
    data class DebugSignals(
        /** The system setting "USB debugging" reads as on. */
        val setting: Boolean,
        /** The active USB function list contains "adb". */
        val usbFunction: Boolean,
        /** The debugging service (adbd) is running. */
        val service: Boolean,
        /** The USB state broadcast says debugging is on. */
        val broadcast: Boolean,
        /** The USB function list as the system gives it, for example "mtp,adb"; may be empty. */
        val functions: String
    ) {
        val any: Boolean get() = setting || usbFunction || service || broadcast
    }

    /** Asks every source without stopping at the first yes. Can be slow: keep it off the main thread. */
    fun debuggingSignals(context: Context): DebugSignals {
        val setting = try {
            Settings.Global.getInt(context.contentResolver, Settings.Global.ADB_ENABLED, 0) == 1
        } catch (_: RuntimeException) {
            false
        }
        val functions = usbFunctions()
        return DebugSignals(
            setting = setting,
            usbFunction = functions.contains("adb"),
            service = systemProperty("init.svc.adbd") == "running",
            broadcast = usbState(context)?.getBooleanExtra("adb", false) == true,
            functions = functions.filter { it.isNotEmpty() }.joinToString(",")
        )
    }

    /** True when the tablet is plugged into a computer's USB port (not a wall charger). */
    fun cablePlugged(context: Context): Boolean {
        val state = usbState(context)
        if (state != null && state.hasExtra("connected")) {
            return state.getBooleanExtra("connected", false)
        }
        return try {
            val battery = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            battery?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) == BatteryManager.BATTERY_PLUGGED_USB
        } catch (_: RuntimeException) {
            false
        }
    }

    /** The sticky USB state broadcast: extras "connected", "configured" and "adb". */
    private fun usbState(context: Context): Intent? = try {
        context.registerReceiver(null, IntentFilter("android.hardware.usb.action.USB_STATE"))
    } catch (_: RuntimeException) {
        null
    }

    /** Active USB functions, for example "mtp,adb". */
    private fun usbFunctions(): List<String> {
        val value = systemProperty("sys.usb.state").ifEmpty { systemProperty("sys.usb.config") }
        return value.split(',').map { it.trim() }
    }

    private fun systemProperty(name: String): String {
        try {
            val type = Class.forName("android.os.SystemProperties")
            val value = type.getMethod("get", String::class.java).invoke(null, name) as? String
            if (!value.isNullOrEmpty()) return value
        } catch (_: ReflectiveOperationException) {
        } catch (_: RuntimeException) {
        }
        return try {
            val process = ProcessBuilder("getprop", name).redirectErrorStream(true).start()
            val text = process.inputStream.bufferedReader().use { it.readLine().orEmpty().trim() }
            process.destroy()
            text
        } catch (_: java.io.IOException) {
            ""
        } catch (_: RuntimeException) {
            ""
        }
    }

    /** One plain sentence for each of the two checks. */
    fun describe(context: Context): String {
        val debugging = context.getString(
            if (debuggingEnabled(context)) R.string.usb_check_debug_on else R.string.usb_check_debug_off
        )
        val cable = context.getString(
            if (cablePlugged(context)) R.string.usb_check_cable_on else R.string.usb_check_cable_off
        )
        return debugging + "\n" + cable
    }

    /**
     * Opens Developer options, or the device-information screen when they are still hidden.
     * Returns false if that fallback was used so the caller can explain the Build number tap.
     */
    fun openDeveloperOptions(context: Context): Boolean {
        val developerOn = try {
            Settings.Global.getInt(
                context.contentResolver, Settings.Global.DEVELOPMENT_SETTINGS_ENABLED, 0
            ) == 1
        } catch (_: RuntimeException) {
            false
        }
        if (developerOn && start(context, Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS)) return true
        if (!start(context, Settings.ACTION_DEVICE_INFO_SETTINGS)) start(context, Settings.ACTION_SETTINGS)
        return false
    }

    private fun start(context: Context, action: String): Boolean = try {
        context.startActivity(Intent(action).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        true
    } catch (_: RuntimeException) {
        false
    }
}
