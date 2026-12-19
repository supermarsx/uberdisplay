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
    private lateinit var usbPanel: View
    private lateinit var usbKindToggle: MaterialButtonToggleGroup
    private lateinit var usbSummary: TextView
    private lateinit var usbStatus: TextView
    private lateinit var usbAction: com.google.android.material.button.MaterialButton
    private var usbFacts: com.supermarsx.uberdisplay.ui.UsbStatus.Facts? = null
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
        usbPanel = findViewById(R.id.usbPanel)
        usbKindToggle = findViewById(R.id.usbKindToggle)
        usbSummary = findViewById(R.id.usbSummary)
        usbStatus = findViewById(R.id.usbStatus)
        usbAction = findViewById(R.id.usbAction)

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
            refreshUsb()
        }

        usbKindToggle.check(usbKindButton(SessionUi.usbKind(this)))
        usbKindToggle.addOnButtonCheckedListener { _, checkedId, isChecked ->
            if (!isChecked) return@addOnButtonCheckedListener
            val kind = when (checkedId) {
                R.id.usbKindAccessory -> com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_ACCESSORY
                R.id.usbKindTether -> com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_TETHER
                R.id.usbKindAdb -> com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_ADB
                else -> com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_AUTO
            }
            if (SessionUi.usbKind(this) != kind) {
                SessionUi.setUsbKind(this, kind)
                usbFacts = null
            }
            renderMode()
            refreshUsb()
        }
        usbAction.setOnClickListener {
            usbFacts?.let { com.supermarsx.uberdisplay.ui.UsbStatus.runAction(this, it) }
            refreshUsb()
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
        findViewById<View>(R.id.touchpadButton).setOnClickListener {
            startActivity(Intent(this, com.supermarsx.uberdisplay.ui.TouchpadActivity::class.java))
        }
        findViewById<View>(R.id.deckButton).setOnClickListener {
            startActivity(Intent(this, com.supermarsx.uberdisplay.ui.DeckActivity::class.java))
        }
        findViewById<View>(R.id.sonarPenButton).setOnClickListener {
            startActivity(Intent(this, SonarPenCalibrationActivity::class.java))
        }
        findViewById<View>(R.id.guideButton).setOnClickListener {
            startActivity(Intent(this, OnboardingActivity::class.java))
        }
        findViewById<View>(R.id.hostsButton).setOnClickListener {
            startActivity(
                Intent(this, com.supermarsx.uberdisplay.settings.SettingsActivity::class.java)
                    .putExtra(com.supermarsx.uberdisplay.settings.SettingsActivity.EXTRA_TAB, R.xml.prefs_pcs)
            )
        }
        findViewById<View>(R.id.pairButton).setOnClickListener {
            startActivity(Intent(this, com.supermarsx.uberdisplay.pairing.PairActivity::class.java))
        }

        bindConnectionState()
    }

    override fun onStart() {
        super.onStart()
        if (!::prefs.isInitialized || !::modeToggle.isInitialized) return
        com.supermarsx.uberdisplay.sync.DeviceSync.addAppliedListener(profileApplied)
        // Listening while the app is open is ListenerLifecycle's job, for every screen.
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
        // A PC may have opened the direct USB link while another app was in front.
        com.supermarsx.uberdisplay.transport.AccessoryLink.refresh()
        renderMode()
        refreshUsb()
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
                var last: Any? = null
                while (isActive) {
                    // The address too: one PC can take over from another between two looks.
                    // And whether this device is announced on the network, shown below it.
                    val link = Triple(
                        SessionUi.link(),
                        com.supermarsx.uberdisplay.transport.TransportStatus.lastHostAddress,
                        com.supermarsx.uberdisplay.transport.Discovery.state
                    )
                    if (link != last) {
                        last = link
                        renderMode()
                    }
                    // Cable, debugging, accessory and tether come and go without telling us.
                    refreshUsb()
                    delay(1000)
                }
            }
        }
    }

    private fun usbKindButton(kind: String): Int = when (kind) {
        com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_ACCESSORY -> R.id.usbKindAccessory
        com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_TETHER -> R.id.usbKindTether
        com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_ADB -> R.id.usbKindAdb
        else -> R.id.usbKindAuto
    }

    private var usbRefreshing = false

    /** Reads the USB facts off the main thread (some checks are slow) and shows them. */
    private fun refreshUsb() {
        if (!SessionUi.isUsbMode(this) || usbRefreshing) return
        usbRefreshing = true
        val context = applicationContext
        lifecycleScope.launch {
            val facts = try {
                kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                    com.supermarsx.uberdisplay.ui.UsbStatus.gather(context)
                }
            } catch (_: RuntimeException) {
                null
            } finally {
                usbRefreshing = false
            }
            // The mode may have been switched while this was being read.
            if (facts != null && facts.chosen == SessionUi.usbKind(context) && facts != usbFacts) {
                usbFacts = facts
                renderMode()
            }
        }
    }

    /** The USB mode selector under the Wi-Fi / USB choice, its one-line status and the details. */
    private fun renderUsbPanel(usb: Boolean) {
        usbPanel.visibility = if (usb) View.VISIBLE else View.GONE
        if (!usb) return
        val kind = SessionUi.usbKind(this)
        // Settings may have changed it; keep both places in step.
        val button = usbKindButton(kind)
        if (usbKindToggle.checkedButtonId != button) usbKindToggle.check(button)
        val facts = usbFacts?.takeIf { it.chosen == kind }
        if (facts == null) {
            usbSummary.setText(R.string.device_checking)
            usbStatus.text = ""
            usbAction.visibility = View.GONE
            return
        }
        val status = com.supermarsx.uberdisplay.ui.UsbStatus
        usbSummary.text = status.nextText(this, facts)
        usbStatus.text = status.detected(this, facts).joinToString("\n")
        val label = status.actionLabel(facts)
        usbAction.visibility = if (label == 0) View.GONE else View.VISIBLE
        if (label != 0) usbAction.setText(label)
    }

    private fun renderMode() {
        val usb = SessionUi.isUsbMode(this)
        // Pairing by QR belongs to the network path: it sits under the Wi-Fi address and
        // is not offered while USB is chosen.
        findViewById<View>(R.id.pairButton).visibility = if (usb) View.GONE else View.VISIBLE
        // In Automatic the texts follow the path in effect, once it has been worked out.
        val kind = SessionUi.usbKind(this).let { chosen ->
            usbFacts?.takeIf { it.chosen == chosen }?.kind
                ?: if (chosen == com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_AUTO) {
                    com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_ADB
                } else chosen
        }
        val accessory = usb && kind == com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_ACCESSORY
        val tether = usb && kind == com.supermarsx.uberdisplay.transport.ConnectionSettings.USB_TETHER
        renderUsbPanel(usb)
        val link = SessionUi.link()
        findViewById<TextView>(R.id.discoveryStatus).text = com.supermarsx.uberdisplay.ui.HostText
            .discovery(this, com.supermarsx.uberdisplay.transport.Discovery.state)
        if (link == SessionUi.Link.LINKED) {
            // Which PC it is and how it is connected: its name when known, else its address.
            statusText.text = SessionUi.connectedText(this)
            statusDetail.setText(R.string.home_connected_detail)
            statusDot.backgroundTintList = ContextCompat.getColorStateList(this, R.color.ud_ok)
        } else if (lastState == ConnectionState.ERROR) {
            statusText.setText(R.string.home_error)
            statusDetail.setText(R.string.home_error_detail)
            statusDot.backgroundTintList = ContextCompat.getColorStateList(this, R.color.ud_danger)
        } else {
            // Say plainly whether a PC could connect right now.
            val life = com.supermarsx.uberdisplay.ui.ListenerLifecycle
            val port = com.supermarsx.uberdisplay.transport.TransportStatus.tcpPort
            statusText.text = when {
                link == SessionUi.Link.WAITING -> getString(R.string.home_listening_port, port)
                life.idleStopped -> getString(R.string.home_not_listening_idle, life.idleStopMinutes)
                SessionUi.paused -> getString(R.string.home_not_listening_paused)
                else -> getString(R.string.home_not_listening)
            }
            statusDetail.setText(
                when {
                    accessory -> R.string.home_ready_detail_usb_direct
                    tether -> R.string.home_ready_detail_usb_tether
                    usb -> R.string.home_ready_detail_usb
                    else -> R.string.home_ready_detail_wifi
                }
            )
            SessionUi.setDot(statusDot, link)
        }
        // A low battery is said on Home, under whatever the connection state is.
        com.supermarsx.uberdisplay.power.BatterySaver.warning(this)?.let {
            statusDetail.text = getString(R.string.home_detail_with_warning, statusDetail.text, it)
        }

        val addresses = SessionUi.addresses(this)
        when {
            accessory -> {
                // Nothing to type on the PC: the cable itself is the address.
                addressText.setText(R.string.address_usb)
                addressPort.visibility = View.GONE
                addressHint.setText(R.string.address_usb_direct_hint)
            }
            tether -> {
                val active = usbFacts?.takeIf { it.kind == kind }?.tether
                if (active == null) {
                    addressText.setText(R.string.address_tether_off)
                    addressHint.setText(R.string.address_usb_tether_off_hint)
                } else {
                    addressText.text = active.address
                    addressHint.setText(R.string.address_usb_tether_hint)
                }
                addressPort.visibility = View.VISIBLE
                addressPort.text = getString(R.string.address_port, SessionUi.port(this))
            }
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
