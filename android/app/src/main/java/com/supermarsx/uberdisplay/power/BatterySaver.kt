package com.supermarsx.uberdisplay.power

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import android.view.WindowManager
import androidx.preference.PreferenceManager
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.R
import java.util.WeakHashMap

/** Reads the battery, the Battery settings and applies [BatteryPolicy] to session screens. */
object BatterySaver {
    const val KEY_MODE = "battery_saver_mode"
    const val KEY_BELOW = "battery_saver_below"
    const val KEY_CAP_REFRESH = "battery_cap_refresh"
    const val KEY_DIM = "battery_dim_idle"
    const val KEY_AWAKE_CHARGING = "battery_awake_charging_only"
    const val KEY_IDLE_STOP = "battery_idle_stop_min"
    const val KEY_WARN = "battery_warn_pct"

    /** A session screen untouched for this long is dimmed while the saver is on. */
    const val DIM_AFTER_MS = 60_000L
    private const val DIM_BRIGHTNESS = 0.05f

    fun settings(context: Context): BatteryPolicy.Settings {
        val prefs = PreferenceManager.getDefaultSharedPreferences(context)
        return BatteryPolicy.Settings(
            mode = prefs.getString(KEY_MODE, BatteryPolicy.MODE_SYSTEM) ?: BatteryPolicy.MODE_SYSTEM,
            belowPct = prefs.getInt(KEY_BELOW, 30),
            capRefresh = prefs.getBoolean(KEY_CAP_REFRESH, true),
            dimWhenIdle = prefs.getBoolean(KEY_DIM, true),
            awakeOnlyCharging = prefs.getBoolean(KEY_AWAKE_CHARGING, false),
            idleStopMin = prefs.getString(KEY_IDLE_STOP, "0")?.toIntOrNull() ?: 0,
            warnPct = prefs.getInt(KEY_WARN, 15)
        )
    }

    fun state(context: Context): BatteryPolicy.State {
        val app = context.applicationContext
        // A sticky broadcast: registering with no receiver just returns the last one.
        val intent = try {
            app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        } catch (e: RuntimeException) {
            null
        }
        val level = intent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = intent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val plugged = intent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0
        val power = app.getSystemService(Context.POWER_SERVICE) as? PowerManager
        return BatteryPolicy.State(
            levelPct = if (level < 0 || scale <= 0) -1 else level * 100 / scale,
            charging = plugged != 0,
            systemSaver = power?.isPowerSaveMode == true
        )
    }

    fun limits(context: Context): BatteryPolicy.Limits {
        val keepAwake = PreferenceManager.getDefaultSharedPreferences(context)
            .getBoolean("display_keep_awake", true)
        return BatteryPolicy.limits(settings(context), state(context), keepAwake)
    }

    /** True when the system lets the app run without battery restrictions. */
    fun exempt(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return true
        val power = context.getSystemService(Context.POWER_SERVICE) as? PowerManager ?: return false
        return power.isIgnoringBatteryOptimizations(context.packageName)
    }

    /**
     * Opens the system's list of battery optimisation exemptions; the person changes it
     * there. The app does not hold `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS` and never asks
     * for the exemption directly. Falls back to the app's own system page.
     */
    fun openOptimisationSettings(context: Context): Boolean {
        val intents = mutableListOf<Intent>()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            intents += Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
        }
        intents += Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + context.packageName))
        for (intent in intents) {
            try {
                context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                return true
            } catch (e: RuntimeException) {
                Diagnostics.logInfo("battery_settings_unavailable ${intent.action}")
            }
        }
        return false
    }

    /** "82%, charging. Battery saver: on" */
    fun describe(context: Context): String {
        val state = state(context)
        val limits = BatteryPolicy.limits(settings(context), state, true)
        val level = if (state.levelPct < 0) context.getString(R.string.battery_level_unknown)
        else context.getString(R.string.battery_level, state.levelPct)
        val power = context.getString(if (state.charging) R.string.battery_charging else R.string.battery_on_battery)
        val saver = context.getString(if (limits.saverActive) R.string.battery_saver_on else R.string.battery_saver_off)
        return context.getString(R.string.battery_line, level, power, saver)
    }

    /** The warning for Home, or null when the level is fine. */
    fun warning(context: Context): String? {
        val state = state(context)
        if (!BatteryPolicy.limits(settings(context), state, true).warn) return null
        return context.getString(R.string.battery_warning, state.levelPct)
    }

    // --- Dimming an idle session screen ---

    private val handler by lazy { Handler(Looper.getMainLooper()) }
    private val dimmers = WeakHashMap<Activity, Runnable>()

    /** Called by a session screen for every touch or key: undims and restarts the wait. */
    fun userActive(activity: Activity) {
        setBrightness(activity, WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE)
        val dimmer = dimmers.getOrPut(activity) {
            Runnable {
                if (!activity.isFinishing && limits(activity).dimWhenIdle) {
                    setBrightness(activity, DIM_BRIGHTNESS)
                }
            }
        }
        handler.removeCallbacks(dimmer)
        if (limits(activity).dimWhenIdle) handler.postDelayed(dimmer, DIM_AFTER_MS)
    }

    /** Called when a session screen leaves view. */
    fun release(activity: Activity) {
        dimmers.remove(activity)?.let { handler.removeCallbacks(it) }
        setBrightness(activity, WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE)
    }

    private fun setBrightness(activity: Activity, value: Float) {
        val attributes = activity.window.attributes
        if (attributes.screenBrightness != value) {
            attributes.screenBrightness = value
            activity.window.attributes = attributes
        }
    }
}
