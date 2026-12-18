package com.supermarsx.uberdisplay.sonarpen

import android.Manifest
import android.content.pm.PackageManager
import android.os.Bundle
import android.view.KeyEvent
import android.widget.Button
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.preference.PreferenceManager
import com.greenbulb.sonarpen.SonarPenCallBack
import com.greenbulb.sonarpen.SonarPenUtilities
import com.supermarsx.uberdisplay.R

/** Local test only: no pointer events or audio leave this screen. */
class SonarPenCalibrationActivity : AppCompatActivity() {
    private lateinit var status: TextView
    private lateinit var testButton: Button
    private lateinit var pressure: TextView
    private lateinit var pressureBar: ProgressBar
    private lateinit var count: TextView
    private lateinit var pad: SonarPenTestView
    private var sdk: SonarPenUtilities? = null
    private var running = false
    private var visible = false
    private var startAfterPermission = false
    private var generation = 0L
    private var presses = 0

    private val requestMicrophone = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        startAfterPermission = granted
        if (!granted) status.setText(R.string.sonarpen_permission_needed)
        startIfRequested()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_sonarpen_calibration)
        com.supermarsx.uberdisplay.ui.Backdrop.install(this, R.drawable.bg_pen)
        status = findViewById(R.id.sonarpenTestStatus)
        testButton = findViewById(R.id.sonarpenToggleTest)
        pressure = findViewById(R.id.sonarpenPressureLabel)
        pressureBar = findViewById(R.id.sonarpenPressureBar)
        count = findViewById(R.id.sonarpenButtonCount)
        pad = findViewById(R.id.sonarpenTestPad)
        resetReadings()

        testButton.setOnClickListener {
            if (running) {
                stopTest()
            } else if (hasMicrophone()) {
                startTest()
            } else {
                requestMicrophone.launch(Manifest.permission.RECORD_AUDIO)
            }
        }
        findViewById<Button>(R.id.sonarpenOpenCalibration).setOnClickListener {
            stopTest()
            try {
                // Open only the installed calibration app, never a marketplace fallback.
                val launch = packageManager.getLaunchIntentForPackage("com.greenbulb.calibrate")
                if (launch != null) startActivity(launch) else calibrationUnavailable()
            } catch (_: RuntimeException) {
                calibrationUnavailable()
            } catch (_: LinkageError) {
                calibrationUnavailable()
            }
        }
    }

    override fun onResume() {
        super.onResume()
        visible = true
        startIfRequested()
    }

    override fun onPause() {
        visible = false
        stopTest()
        super.onPause()
    }

    // Some releases emit the shortcut callback through the SDK key-event filter.
    override fun dispatchKeyEvent(event: KeyEvent): Boolean =
        if (running && sdk?.isSonicPenButton(event) == true) true
        else super.dispatchKeyEvent(event)

    private fun startIfRequested() {
        if (startAfterPermission && visible) {
            startAfterPermission = false
            startTest()
        }
    }

    private fun hasMicrophone(): Boolean = ContextCompat.checkSelfPermission(
        this, Manifest.permission.RECORD_AUDIO
    ) == PackageManager.PERMISSION_GRANTED

    private fun startTest() {
        if (!visible || running || !hasMicrophone()) return
        val token = ++generation
        running = true
        resetReadings()
        status.setText(R.string.sonarpen_test_starting)
        testButton.setText(R.string.sonarpen_stop_test)
        try {
            val pen = SonarPenUtilities(this)
            sdk = pen
            val prefs = PreferenceManager.getDefaultSharedPreferences(this)
            pen.setByPassDetectionAsDefault(false)
            pen.setPressureTuneFormula(
                if (prefs.getString("sonarpen_pressure_curve", "1") == "0") 0 else 1
            )
            pen.setUseTouchSize(prefs.getBoolean("sonarpen_touch_size", true))
            pen.setSkipFingerTouchEvent(prefs.getBoolean("sonarpen_pen_only", false))
            pen.addSonarPenCallback(object : SonarPenCallBack {
                override fun onSonarPenButtonPressed() {
                    testButton.post {
                        if (running && generation == token) {
                            presses++
                            count.text = getString(R.string.sonarpen_test_button_count, presses)
                        }
                    }
                }

                override fun onSonarPenStatusChange(state: Int) {
                    testButton.post {
                        if (running && generation == token) showSdkStatus(state)
                    }
                }
            })
            pad.penSample = { pointerId, value ->
                if (!running || generation != token ||
                    pointerId != pen.getSystemPenId() || !value.isFinite()
                ) {
                    false
                } else {
                    val percent = (value.coerceIn(0f, 1f) * 100).toInt()
                    pressure.text = getString(R.string.sonarpen_test_pressure, percent)
                    pressureBar.progress = percent
                    true
                }
            }
            pen.addSonarPenToView(pad)
            pen.reloadOnResume()
            if (pen.start() != pen.NO_ERROR) failTest()
        } catch (_: RuntimeException) {
            failTest()
        } catch (_: LinkageError) {
            failTest()
        }
    }

    private fun showSdkStatus(state: Int) {
        when (state) {
            SonarPenCallBack.INIT_STAGE -> status.setText(R.string.sonarpen_test_starting)
            SonarPenCallBack.CALIBRATE_STAGE,
            SonarPenCallBack.CALIBRATE_SONAR_PEN ->
                status.setText(R.string.sonarpen_test_calibrating)
            SonarPenCallBack.WAITING_HEADSET,
            SonarPenCallBack.SONAR_PEN_NOT_PLUGED,
            SonarPenCallBack.SONAR_PEN_NOT_PRESS ->
                status.setText(R.string.sonarpen_test_waiting)
            SonarPenCallBack.SONAR_PEN_PRESSED ->
                status.setText(R.string.sonarpen_test_detected)
            SonarPenCallBack.INIT_FAIL,
            SonarPenCallBack.AUDIO_CHANNEL_FAIL -> failTest()
            SonarPenCallBack.AUDIO_VOL_CANT_CHANGE ->
                status.setText(R.string.sonarpen_test_volume_error)
            SonarPenCallBack.CLOSED_STAGE -> stopTest()
        }
    }

    private fun failTest() {
        stopTest()
        status.setText(R.string.sonarpen_test_error)
    }

    private fun stopTest() {
        val pen = sdk
        sdk = null
        running = false
        generation++ // Discard callbacks queued by a previous test.
        pad.penSample = null
        pad.setOnTouchListener(null)
        pad.setOnKeyListener(null)
        pad.parent?.requestDisallowInterceptTouchEvent(false)
        if (pen != null) {
            try {
                pen.stop()
            } catch (_: RuntimeException) {
                resetReadings()
                status.setText(R.string.sonarpen_test_error)
                testButton.setText(R.string.sonarpen_start_test)
                return
            } catch (_: LinkageError) {
                status.setText(R.string.sonarpen_test_error)
                testButton.setText(R.string.sonarpen_start_test)
                return
            }
        }
        resetReadings()
        status.setText(R.string.sonarpen_test_idle)
        testButton.setText(R.string.sonarpen_start_test)
    }

    private fun resetReadings() {
        presses = 0
        count.text = getString(R.string.sonarpen_test_button_count, 0)
        pressure.text = getString(R.string.sonarpen_test_pressure, 0)
        pressureBar.progress = 0
        pad.clearStroke()
    }

    private fun calibrationUnavailable() {
        Toast.makeText(this, R.string.sonarpen_calibration_unavailable, Toast.LENGTH_LONG).show()
    }
}
