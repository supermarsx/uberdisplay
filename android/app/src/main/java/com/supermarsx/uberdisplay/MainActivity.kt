package com.supermarsx.uberdisplay

import android.content.Intent
import android.content.SharedPreferences
import android.os.Bundle
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.google.android.material.button.MaterialButtonToggleGroup
import com.google.android.material.materialswitch.MaterialSwitch
import com.supermarsx.uberdisplay.settings.SettingsActivity
import com.supermarsx.uberdisplay.sonarpen.SonarPenCalibrationActivity
import com.supermarsx.uberdisplay.sonarpen.SonarPenStatus
import com.supermarsx.uberdisplay.ui.KeyboardActivity
import com.supermarsx.uberdisplay.ui.MirrorActivity
import com.supermarsx.uberdisplay.ui.OnboardingActivity
import com.supermarsx.uberdisplay.ui.SessionUi
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class MainActivity : AppCompatActivity() {
    private lateinit var rootToggle: MaterialSwitch
    private lateinit var rootStatus: TextView
    private lateinit var sonarPenStatus: TextView
    private lateinit var statusDot: View
    private lateinit var statusText: TextView
    private lateinit var statusDetail: TextView
    private lateinit var addressText: TextView
    private lateinit var addressPort: TextView
    private lateinit var addressHint: TextView
    private lateinit var modeToggle: MaterialButtonToggleGroup
    private lateinit var prefs: SharedPreferences
    private var lastState: ConnectionState = ConnectionState.IDLE

    private val prefListener =
        SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key != null && key.startsWith("connection_")) renderMode()
        }

    // A profile pushed by the PC while Home is open.
    private val profileApplied: (Set<String>) -> Unit = { changed ->
        if (com.supermarsx.uberdisplay.ui.Backdrop.affectedBy(changed)) {
            com.supermarsx.uberdisplay.ui.Backdrop.refresh(this)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppServices.init(this)
        prefs = SessionUi.prefs(this)

        if (!prefs.getBoolean(OnboardingActivity.PREF_DONE, false)) {
            startActivity(Intent(this, OnboardingActivity::class.java))
            finish()
            return
        }

        setContentView(R.layout.activity_main)
        com.supermarsx.uberdisplay.ui.Backdrop.install(this, R.drawable.bg_home)
        applyResponsivePanes()

        rootToggle = findViewById(R.id.rootToggle)
        rootStatus = findViewById(R.id.rootStatus)
        sonarPenStatus = findViewById(R.id.sonarPenStatus)
        statusDot = findViewById(R.id.statusDot)
        statusText = findViewById(R.id.statusText)
        statusDetail = findViewById(R.id.statusDetail)
        addressText = findViewById(R.id.addressText)
        addressPort = findViewById(R.id.addressPort)
        addressHint = findViewById(R.id.addressHint)
        modeToggle = findViewById(R.id.modeToggle)

        findViewById<TextView>(R.id.versionText).text =
            getString(
                R.string.version_label,
                packageManager.getPackageInfo(packageName, 0).versionName ?: ""
            )

        rootToggle.isChecked = prefs.getBoolean("use_root_module", false)
        rootToggle.setOnCheckedChangeListener { _, isChecked ->
            prefs.edit().putBoolean("use_root_module", isChecked).apply()
            updateRootStatus()
        }

        modeToggle.check(if (SessionUi.isUsbMode(this)) R.id.modeUsb else R.id.modeWifi)
        modeToggle.addOnButtonCheckedListener { _, checkedId, isChecked ->
            if (!isChecked) return@addOnButtonCheckedListener
            val mode = if (checkedId == R.id.modeUsb) "aoap" else "tcp"
            if (prefs.getString("connection_mode", "tcp") != mode) {
                prefs.edit().putString("connection_mode", mode).apply()
            }
            renderMode()
        }

        findViewById<View>(R.id.settingsButton).setOnClickListener {
            startActivity(Intent(this, SettingsActivity::class.java))
        }
        findViewById<View>(R.id.connectButton).setOnClickListener {
            startActivity(Intent(this, MirrorActivity::class.java))
        }
        findViewById<View>(R.id.keyboardButton).setOnClickListener {
            startActivity(Intent(this, KeyboardActivity::class.java))
        }
        findViewById<View>(R.id.macroButton).setOnClickListener {
            startActivity(Intent(this, com.supermarsx.uberdisplay.ui.MacroDeckActivity::class.java))
        }
        findViewById<View>(R.id.sonarPenButton).setOnClickListener {
            startActivity(Intent(this, SonarPenCalibrationActivity::class.java))
        }
        findViewById<View>(R.id.guideButton).setOnClickListener {
            startActivity(Intent(this, OnboardingActivity::class.java))
        }

        bindConnectionState()
    }

    override fun onStart() {
        super.onStart()
        if (!::prefs.isInitialized || !::modeToggle.isInitialized) return
        com.supermarsx.uberdisplay.sync.DeviceSync.addAppliedListener(profileApplied)
        // "Start listening when the app opens": the PC can connect before a screen is picked.
        if (prefs.getBoolean("connection_auto_listen", false)) SessionUi.ensureStarted(this)
    }

    override fun onStop() {
        super.onStop()
        com.supermarsx.uberdisplay.sync.DeviceSync.removeAppliedListener(profileApplied)
    }

    override fun onResume() {
        super.onResume()
        if (!::prefs.isInitialized || !::modeToggle.isInitialized) return
        prefs.registerOnSharedPreferenceChangeListener(prefListener)
        modeToggle.check(if (SessionUi.isUsbMode(this)) R.id.modeUsb else R.id.modeWifi)
        renderMode()
        updateRootStatus()
        updateSonarPenStatus()
    }

    override fun onPause() {
        super.onPause()
        if (::prefs.isInitialized) prefs.unregisterOnSharedPreferenceChangeListener(prefListener)
    }

    /** Stacks the two halves on narrow screens and puts them side by side on wide ones. */
    private fun applyResponsivePanes() {
        val twoPane = resources.getBoolean(R.bool.two_pane)
        val container = findViewById<LinearLayout>(R.id.paneContainer)
        container.orientation = if (twoPane) LinearLayout.HORIZONTAL else LinearLayout.VERTICAL
        for (id in intArrayOf(R.id.paneStatus, R.id.paneActions)) {
            val pane = findViewById<View>(id)
            val params = pane.layoutParams as LinearLayout.LayoutParams
            if (twoPane) {
                params.width = 0
                params.weight = 1f
            } else {
                params.width = LinearLayout.LayoutParams.MATCH_PARENT
                params.weight = 0f
            }
            pane.layoutParams = params
        }
    }

    private fun bindConnectionState() {
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                AppServices.connectionController.stateStore().state.collect { state ->
                    lastState = state
                    renderMode()
                }
            }
        }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                // The listener can be running while Home is in front, so keep the status true.
                var last: Pair<SessionUi.Link, String>? = null
                while (isActive) {
                    // The address too: one PC can take over from another between two looks.
                    val link = SessionUi.link() to
                        com.supermarsx.uberdisplay.transport.TransportStatus.lastHostAddress
                    if (link != last) {
                        last = link
                        renderMode()
                    }
                    delay(1000)
                }
            }
        }
    }

    private fun renderMode() {
        val usb = SessionUi.isUsbMode(this)
        val link = SessionUi.link()
        if (link == SessionUi.Link.LINKED) {
            // Which PC it is: the address, as the protocol carries no host name.
            statusText.text = SessionUi.connectedText(this)
            statusDetail.setText(R.string.home_connected_detail)
            statusDot.backgroundTintList = ContextCompat.getColorStateList(this, R.color.ud_ok)
        } else if (lastState == ConnectionState.ERROR) {
            statusText.setText(R.string.home_error)
            statusDetail.setText(R.string.home_error_detail)
            statusDot.backgroundTintList = ContextCompat.getColorStateList(this, R.color.ud_danger)
        } else {
            statusText.setText(R.string.home_ready)
            statusDetail.setText(
                if (usb) R.string.home_ready_detail_usb else R.string.home_ready_detail_wifi
            )
            statusDot.backgroundTintList = ContextCompat.getColorStateList(this, R.color.ud_ok)
        }

        val addresses = SessionUi.addresses(this)
        when {
            usb -> {
                addressText.setText(R.string.address_usb)
                // The host forwards the cable to this port.
                addressPort.visibility = View.VISIBLE
                addressPort.text = getString(R.string.address_port, SessionUi.port(this))
                addressHint.setText(R.string.address_usb_hint)
            }
            addresses.isEmpty() -> {
                addressText.setText(R.string.address_none)
                addressPort.visibility = View.GONE
                addressHint.setText(R.string.address_none_hint)
            }
            else -> {
                // Several networks: any of these reaches the tablet.
                addressText.text = addresses.joinToString("\n")
                addressPort.visibility = View.VISIBLE
                addressPort.text = getString(R.string.address_port, SessionUi.port(this))
                addressHint.setText(R.string.address_hint)
            }
        }
    }

    private fun updateRootStatus() {
        if (!rootToggle.isChecked) {
            rootStatus.setText(R.string.root_module_status_disabled)
            return
        }

        rootStatus.setText(R.string.root_module_status_checking)
        Thread {
            val status = RootModuleStatus.checkStatus()
            val handshake = RootModuleStatus.checkHandshakeCaps()
            runOnUiThread {
                if (!rootToggle.isChecked) {
                    rootStatus.setText(R.string.root_module_status_disabled)
                    return@runOnUiThread
                }
                rootStatus.text = when (status) {
                    RootModuleStatus.Status.HANDSHAKE_OK -> {
                        val capsHex = "0x" + handshake.caps.toString(16).padStart(8, '0')
                        getString(R.string.root_module_status_detected_with_caps, capsHex)
                    }
                    RootModuleStatus.Status.NOT_DETECTED ->
                        getString(R.string.root_module_status_not_detected)
                    RootModuleStatus.Status.UNREACHABLE ->
                        getString(R.string.root_module_status_unreachable)
                }
            }
        }.start()
    }

    private fun updateSonarPenStatus() {
        sonarPenStatus.setText(
            when (SonarPenStatus.currentStatus(this)) {
                SonarPenStatus.Status.READY -> R.string.extras_pen_ready
                else -> R.string.extras_pen_needed
            }
        )
    }
}
