package com.supermarsx.uberdisplay.ui

import android.app.Activity
import android.content.Context
import android.content.SharedPreferences
import android.hardware.display.DisplayManager
import android.os.Build
import android.view.Display
import androidx.preference.ListPreference
import androidx.preference.Preference
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.media.DeviceDisplay
import com.supermarsx.uberdisplay.power.BatterySaver

/** The device side of [RefreshMode]: reads the display, applies the choice, fills the setting row. */
object RefreshSetting {
    /** Moves a stored value of the old switch to the new setting. Safe to call every time. */
    fun migrate(prefs: SharedPreferences) {
        if (!prefs.contains(RefreshMode.LEGACY_KEY)) return
        val legacy = try {
            prefs.getBoolean(RefreshMode.LEGACY_KEY, true)
        } catch (_: ClassCastException) {
            null
        }
        val current = if (prefs.contains(RefreshMode.KEY)) choice(prefs) else null
        val editor = prefs.edit().remove(RefreshMode.LEGACY_KEY)
        RefreshMode.migrate(current, legacy)?.let { editor.putString(RefreshMode.KEY, it) }
        editor.apply()
    }

    fun choice(prefs: SharedPreferences): String = try {
        prefs.getString(RefreshMode.KEY, RefreshMode.AUTO) ?: RefreshMode.AUTO
    } catch (_: ClassCastException) {
        RefreshMode.AUTO
    }

    /** The refresh rates [display] has at the resolution it runs in now. */
    fun rates(display: Display?): List<Float> {
        if (display == null) return emptyList()
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                val current = display.mode
                display.supportedModes
                    .filter { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight }
                    .map { it.refreshRate }
            } else {
                @Suppress("DEPRECATION")
                display.supportedRefreshRates.toList()
            }
        } catch (_: RuntimeException) {
            emptyList()
        }
    }

    private fun display(context: Context): Display? =
        (context as? Activity)?.window?.decorView?.display
            ?: (context.applicationContext.getSystemService(Context.DISPLAY_SERVICE) as? DisplayManager)
                ?.getDisplay(Display.DEFAULT_DISPLAY)

    /**
     * Asks the display for the chosen rate while [activity] is in front: the fastest mode
     * at the current resolution by default, never more than [capHz] when that is set.
     */
    fun apply(activity: Activity, choice: String, capHz: Int?) {
        val window = activity.window
        val display = window.decorView.display ?: display(activity) ?: return
        val rate = RefreshMode.pick(rates(display), choice, capHz)
        val attributes = window.attributes
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            val current = display.mode
            val target = if (rate == null) {
                0
            } else {
                display.supportedModes.firstOrNull {
                    it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight &&
                        it.refreshRate == rate
                }?.modeId ?: 0
            }
            if (attributes.preferredDisplayModeId != target) {
                attributes.preferredDisplayModeId = target
                window.attributes = attributes
            }
        } else {
            // No display modes before Android 6, only a preferred rate.
            val target = rate ?: 0f
            if (attributes.preferredRefreshRate != target) {
                attributes.preferredRefreshRate = target
                window.attributes = attributes
            }
        }
    }

    /**
     * Fills the "Refresh rate" row from the display's real rates and says what applies. With
     * one rate only there is nothing to choose: the row stays, disabled, and says so.
     */
    fun bind(pref: ListPreference) {
        val context = pref.context
        val prefs = pref.sharedPreferences ?: SessionUi.prefs(context)
        migrate(prefs)
        val available = rates(display(context))
        val whole = RefreshMode.rates(available)
        val fastest = whole.lastOrNull()
        val autoLabel = if (fastest == null) {
            context.getString(R.string.refresh_auto)
        } else {
            context.getString(R.string.refresh_auto_hz, fastest.toString())
        }
        pref.entries = (listOf(autoLabel) + whole.map { context.getString(R.string.refresh_hz, it.toString()) })
            .toTypedArray()
        pref.entryValues = RefreshMode.values(available).toTypedArray()
        // The row was inflated before a value of the old switch was moved over.
        val stored = choice(prefs)
        if (pref.value != stored) pref.value = stored
        pref.isEnabled = whole.size > 1
        pref.summaryProvider = Preference.SummaryProvider<ListPreference> { row ->
            summary(row.context, available, row.value)
        }
    }

    private fun summary(context: Context, available: List<Float>, choice: String?): String {
        val whole = RefreshMode.rates(available)
        if (whole.isEmpty()) return context.getString(R.string.pref_refresh_summary)
        if (whole.size == 1) return context.getString(R.string.refresh_summary_single, whole[0].toString())
        val wanted = RefreshMode.chosenHz(choice)
        val free = RefreshMode.pick(available, choice, null)
        val capped = RefreshMode.pick(available, choice, BatterySaver.limits(context).maxRefreshHz)
        val label = when {
            wanted == null -> context.getString(R.string.refresh_auto_hz, whole.last().toString())
            RefreshMode.missing(available, choice) -> return context.getString(
                R.string.refresh_summary_missing, wanted.toString(), DeviceDisplay.formatHz(capped ?: 0f)
            )
            else -> context.getString(R.string.refresh_hz, wanted.toString())
        }
        return if (free != null && capped != null && capped < free) {
            context.getString(R.string.refresh_summary_capped, label, DeviceDisplay.formatHz(capped))
        } else {
            context.getString(R.string.refresh_summary, label)
        }
    }
}
