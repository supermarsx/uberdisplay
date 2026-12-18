package com.supermarsx.uberdisplay

import android.app.Application
import android.content.Context
import androidx.appcompat.app.AppCompatDelegate
import androidx.preference.PreferenceManager

class UberDisplayApp : Application() {
    override fun onCreate() {
        super.onCreate()
        applyTheme(this)
        com.supermarsx.uberdisplay.ui.HostApprovalPrompt.install(this)
        val prefs = PreferenceManager.getDefaultSharedPreferences(this)
        applyRuntimeSettings(prefs)
        prefs.registerOnSharedPreferenceChangeListener(runtimeListener)
        // Device identity, the name the host gives this tablet, and profile sync.
        com.supermarsx.uberdisplay.sync.DeviceSync.install(this)
        // So a host that connects before any session screen opened still gets a refresh rate.
        com.supermarsx.uberdisplay.ui.SessionUi.trackRefreshRate(this)
    }

    // Held in a field: SharedPreferences only keeps a weak reference to its listeners.
    private val runtimeListener =
        android.content.SharedPreferences.OnSharedPreferenceChangeListener { prefs, _ ->
            applyRuntimeSettings(prefs)
        }

    companion object {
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
