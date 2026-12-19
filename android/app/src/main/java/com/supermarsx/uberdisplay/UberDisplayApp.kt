package com.supermarsx.uberdisplay

import android.app.Application
import android.content.Context
import androidx.appcompat.app.AppCompatDelegate
import androidx.preference.PreferenceManager

class UberDisplayApp : Application() {
    override fun onCreate() {
        super.onCreate()
        applyTheme(this)
        // The USB mode used to default to the debugging bridge, and that default was stored
        // whether or not it was chosen. A value stored before the version marker becomes
        // Automatic when it is `adb`; anything stored after the marker is a choice and stays.
        androidx.preference.PreferenceManager.getDefaultSharedPreferences(this).let { stored ->
            val settings = com.supermarsx.uberdisplay.transport.ConnectionSettings
            val version = stored.getInt(settings.KEY_USB_KIND_VERSION, 0)
            if (version < settings.USB_KIND_VERSION) {
                val kept = settings.migrateUsbKind(stored.getString(settings.KEY_USB_KIND, null), version)
                val edit = stored.edit().putInt(settings.KEY_USB_KIND_VERSION, settings.USB_KIND_VERSION)
                    .remove(KEY_USB_AUTO_SEEN)
                if (kept == null) edit.remove(settings.KEY_USB_KIND) else edit.putString(settings.KEY_USB_KIND, kept)
                edit.apply()
            }
        }
        com.supermarsx.uberdisplay.ui.HostApprovalPrompt.install(this)
        // Listens whenever the app is in front, not only on a session screen.
        com.supermarsx.uberdisplay.ui.ListenerLifecycle.install(this)
        // The direct USB link and the display report both need the application context.
        com.supermarsx.uberdisplay.transport.AccessoryLink.install(this)
        com.supermarsx.uberdisplay.media.DeviceDisplay.install(this)
        val prefs = PreferenceManager.getDefaultSharedPreferences(this)
        // The "High refresh rate" switch became the "Refresh rate" choice.
        com.supermarsx.uberdisplay.ui.RefreshSetting.migrate(prefs)
        applyRuntimeSettings(prefs)
        prefs.registerOnSharedPreferenceChangeListener(runtimeListener)
        // Device identity, the name the host gives this tablet, and profile sync.
        com.supermarsx.uberdisplay.sync.DeviceSync.install(this)
        // Announces this device on the network while it listens, when the user switched that on.
        com.supermarsx.uberdisplay.transport.DiscoveryAdvertiser.install(this)
        // Tells the PC on the cable who this device is while USB tethering is the path in use.
        com.supermarsx.uberdisplay.transport.TetherBeaconService.install(this)
        // So a host that connects before any session screen opened still gets a refresh rate.
        com.supermarsx.uberdisplay.ui.SessionUi.trackRefreshRate(this)
    }

    // Held in a field: SharedPreferences only keeps a weak reference to its listeners.
    private val runtimeListener =
        android.content.SharedPreferences.OnSharedPreferenceChangeListener { prefs, _ ->
            applyRuntimeSettings(prefs)
        }

    companion object {
        private const val KEY_USB_AUTO_SEEN = "usb_auto_migrated"

        /** Settings that live in long-lived objects rather than being read by a screen. */
        fun applyRuntimeSettings(prefs: android.content.SharedPreferences) {
            com.supermarsx.uberdisplay.input.Macro.holdMs = prefs.getInt("macro_hold_ms", 25).toLong()
            com.supermarsx.uberdisplay.input.Macro.gapMs = prefs.getInt("macro_gap_ms", 35).toLong()
            AppServices.decoderController.lowLatency = prefs.getBoolean("decoder_low_latency", true)
            Diagnostics.setEnabled(prefs.getBoolean("diagnostics_enabled", true))
        }

        /** Applies the Appearance setting: follow the system, always dark, or always light. */
        fun applyTheme(context: Context) {
            val prefs = PreferenceManager.getDefaultSharedPreferences(context)
            AppCompatDelegate.setDefaultNightMode(
                when (prefs.getString("app_theme", "system")) {
                    "dark" -> AppCompatDelegate.MODE_NIGHT_YES
                    "light" -> AppCompatDelegate.MODE_NIGHT_NO
                    else -> AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM
                }
            )
        }
    }
}
