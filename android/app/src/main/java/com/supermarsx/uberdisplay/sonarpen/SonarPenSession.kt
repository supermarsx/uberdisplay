package com.supermarsx.uberdisplay.sonarpen

import android.app.Activity
import android.view.View
import androidx.preference.PreferenceManager
import com.greenbulb.sonarpen.SonarPenCallBack
import com.greenbulb.sonarpen.SonarPenUtilities
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.input.InputStats
import com.supermarsx.uberdisplay.input.Macro

/**
 * Runs the SonarPen SDK against the second-screen surface for the length of a session. The
 * SDK listens on the microphone and rewrites touches from the pen as stylus events carrying
 * pressure, which the normal pen pipeline then forwards to the host.
 *
 * Off unless the user turns on "Use SonarPen in sessions" and has allowed the microphone.
 */
class SonarPenSession(private val activity: Activity, private val surface: View) {
    private var sdk: SonarPenUtilities? = null

    val isRunning: Boolean get() = sdk != null

    fun start() {
        if (sdk != null) return
        val prefs = PreferenceManager.getDefaultSharedPreferences(activity)
        if (!prefs.getBoolean("sonarpen_session", false)) return
        if (SonarPenStatus.currentStatus(activity) != SonarPenStatus.Status.READY) return
        try {
            val pen = SonarPenUtilities(activity)
            pen.setByPassDetectionAsDefault(false)
            pen.setPressureTuneFormula(
                if (prefs.getString("sonarpen_pressure_curve", "1") == "0") 0 else 1
            )
            pen.setUseTouchSize(prefs.getBoolean("sonarpen_touch_size", true))
            pen.setSkipFingerTouchEvent(prefs.getBoolean("sonarpen_pen_only", false))
            pen.addSonarPenCallback(object : SonarPenCallBack {
                override fun onSonarPenButtonPressed() {
                    InputStats.sonarPenButtonPresses.incrementAndGet()
                    Macro.run(prefs.getString("sonarpen_button_macro", "") ?: "")
                }

                override fun onSonarPenStatusChange(state: Int) {
                    InputStats.sonarPenLastState = state
                    Diagnostics.logInfo("sonarpen_state $state")
                }
            })
            pen.addSonarPenToView(surface)
            pen.reloadOnResume()
            if (pen.start() == pen.NO_ERROR) {
                sdk = pen
                InputStats.sonarPenRunning = true
            } else {
                Diagnostics.logError("sonarpen_start_failed")
                runCatching { pen.stop() }
                // Do not leave the SDK's touch hook on a surface it is not driving.
                surface.setOnTouchListener(null)
            }
        } catch (e: RuntimeException) {
            Diagnostics.logError("sonarpen_start_failed", e)
            surface.setOnTouchListener(null)
        } catch (e: LinkageError) {
            Diagnostics.logError("sonarpen_unavailable", e)
            surface.setOnTouchListener(null)
        }
    }

    /**
     * The pen's button arrives as a headset key on some devices. Returns true when the SDK
     * recognised [event] as that button, in which case nothing else should handle it.
     */
    fun handleKey(event: android.view.KeyEvent): Boolean {
        val pen = sdk ?: return false
        return try {
            pen.isSonicPenButton(event)
        } catch (_: RuntimeException) {
            false
        } catch (_: LinkageError) {
            false
        }
    }

    fun stop() {
        val pen = sdk ?: return
        sdk = null
        InputStats.sonarPenRunning = false
        try {
            pen.stop()
        } catch (_: RuntimeException) {
        } catch (_: LinkageError) {
        }
        surface.setOnTouchListener(null)
    }
}
