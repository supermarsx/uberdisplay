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
    fun debuggingEnabled(context: Context): Boolean = try {
        Settings.Global.getInt(context.contentResolver, Settings.Global.ADB_ENABLED, 0) == 1
    } catch (_: RuntimeException) {
        false
    }

    /** True when the tablet is plugged into a USB port (as opposed to a wall charger). */
    fun cablePlugged(context: Context): Boolean = try {
        val battery = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        battery?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) == BatteryManager.BATTERY_PLUGGED_USB
    } catch (_: RuntimeException) {
        false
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
