package com.supermarsx.uberdisplay.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.view.View
import android.widget.ImageView
import android.widget.TextView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.button.MaterialButtonToggleGroup
import com.google.android.material.materialswitch.MaterialSwitch
import com.google.android.material.progressindicator.LinearProgressIndicator
import com.supermarsx.uberdisplay.MainActivity
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.transport.ConnectionSettings

/** First-run guide: explains the app, asks for what it needs, and sets the basics. */
class OnboardingActivity : AppCompatActivity() {
    /** Each step has its own painting behind it, so moving on feels like turning a page. */
    private enum class Step(val icon: Int, val title: Int, val body: Int, val backdrop: Int) {
        WELCOME(0, R.string.guide_welcome_title, R.string.guide_welcome_body, R.drawable.bg_guide),
        CONNECT(R.drawable.ic_wifi, R.string.guide_connect_title, R.string.guide_connect_body, R.drawable.bg_guide_connect),
        SCREEN(R.drawable.ic_display, R.string.guide_screen_title, R.string.guide_screen_body, R.drawable.bg_guide_screen),
        KEYS(R.drawable.ic_keyboard, R.string.guide_keys_title, R.string.guide_keys_body, R.drawable.bg_guide_keys),
        MACRO(R.drawable.ic_grid, R.string.guide_macro_title, R.string.guide_macro_body, R.drawable.bg_guide_keys),
        TOUCHPAD(R.drawable.ic_touchpad, R.string.guide_touchpad_title, R.string.guide_touchpad_body, R.drawable.bg_guide_pen),
        DECK(R.drawable.ic_deck, R.string.guide_deck_title, R.string.guide_deck_body, R.drawable.bg_guide_keys),
        PEN(R.drawable.ic_pen, R.string.guide_pen_title, R.string.guide_pen_body, R.drawable.bg_guide_pen),
        COMFORT(R.drawable.ic_tune, R.string.guide_comfort_title, R.string.guide_comfort_body, R.drawable.bg_guide_comfort),
        PERMISSIONS(R.drawable.ic_settings, R.string.guide_permissions_title, R.string.guide_permissions_body, R.drawable.bg_guide_comfort),
        BATTERY(R.drawable.ic_tune, R.string.guide_battery_title, R.string.guide_battery_body, R.drawable.bg_guide_comfort),
        DONE(R.drawable.ic_check, R.string.guide_done_title, R.string.guide_done_body, R.drawable.bg_guide_done)
    }

    private val steps = Step.values()
    private var index = 0
    private var micAsked = false
    private var alreadyDone = false

    private val requestMicrophone =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {
            micAsked = true
            render()
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_onboarding)
        val prefs = SessionUi.prefs(this)
        alreadyDone = prefs.getBoolean(PREF_DONE, false)
        index = (savedInstanceState?.getInt(KEY_INDEX) ?: 0).coerceIn(0, steps.lastIndex)
        // Also the restore path after rotation: start on the saved step's painting.
        Backdrop.install(this, steps[index].backdrop)
        micAsked = savedInstanceState?.getBoolean(KEY_MIC_ASKED) ?: false

        findViewById<View>(R.id.guideSkip).setOnClickListener { finishGuide() }
        findViewById<View>(R.id.guideBack).setOnClickListener {
            if (index > 0) index -= 1
            render()
        }
        findViewById<View>(R.id.guideNext).setOnClickListener {
            if (index == steps.lastIndex) finishGuide() else {
                index += 1
                render()
            }
        }
        findViewById<View>(R.id.guidePenAllow).setOnClickListener {
            requestMicrophone.launch(Manifest.permission.RECORD_AUDIO)
        }

        val mode = findViewById<MaterialButtonToggleGroup>(R.id.guideMode)
        mode.check(if (SessionUi.isUsbMode(this)) R.id.guideModeUsb else R.id.guideModeWifi)
        mode.addOnButtonCheckedListener { _, checkedId, isChecked ->
            if (!isChecked) return@addOnButtonCheckedListener
            prefs.edit()
                .putString("connection_mode", if (checkedId == R.id.guideModeUsb) "aoap" else "tcp")
                .apply()
            render()
        }

        // The USB mode and network discovery are the same settings as on Home and in
        // Settings, Connection; a replay of the guide starts from what is stored.
        val usbKind = findViewById<MaterialButtonToggleGroup>(R.id.guideUsbKind)
        usbKind.check(usbKindButton(SessionUi.usbKind(this)))
        usbKind.addOnButtonCheckedListener { _, checkedId, isChecked ->
            if (!isChecked) return@addOnButtonCheckedListener
            val kind = when (checkedId) {
                R.id.guideUsbKindAccessory -> ConnectionSettings.USB_ACCESSORY
                R.id.guideUsbKindTether -> ConnectionSettings.USB_TETHER
                R.id.guideUsbKindAdb -> ConnectionSettings.USB_ADB
                else -> ConnectionSettings.USB_AUTO
            }
            if (SessionUi.usbKind(this) != kind) SessionUi.setUsbKind(this, kind)
            render()
        }
        bindSwitch(R.id.guideDiscovery, com.supermarsx.uberdisplay.transport.Discovery.KEY_ENABLED, false)

        findViewById<View>(R.id.guidePair).setOnClickListener {
            startActivity(Intent(this, com.supermarsx.uberdisplay.pairing.PairActivity::class.java))
        }

        findViewById<View>(R.id.guideUsbDeveloper).setOnClickListener {
            if (!UsbCheck.openDeveloperOptions(this)) {
                android.widget.Toast.makeText(this, R.string.usb_developer_hint, android.widget.Toast.LENGTH_LONG).show()
            }
        }

        bindSwitch(R.id.guideKeepAwake, "display_keep_awake", true)
        bindSwitch(R.id.guideFullscreen, "display_fullscreen", true)
        bindSwitch(R.id.guideHaptics, "kbd_haptics", true)
        bindSwitch(R.id.guideSticky, "kbd_sticky_mods", true)
        bindSwitch(R.id.guidePenSession, "sonarpen_session", false)

        findViewById<View>(R.id.guidePenTest).setOnClickListener {
            startActivity(Intent(this, PenTestActivity::class.java))
        }
        findViewById<View>(R.id.guidePenSettings).setOnClickListener {
            startActivity(
                Intent(this, com.supermarsx.uberdisplay.settings.SettingsActivity::class.java)
                    .putExtra(
                        com.supermarsx.uberdisplay.settings.SettingsActivity.EXTRA_TAB,
                        R.xml.prefs_pen
                    )
            )
        }

        render()
    }

    private fun usbKindButton(kind: String): Int = when (kind) {
        ConnectionSettings.USB_ACCESSORY -> R.id.guideUsbKindAccessory
        ConnectionSettings.USB_TETHER -> R.id.guideUsbKindTether
        ConnectionSettings.USB_ADB -> R.id.guideUsbKindAdb
        else -> R.id.guideUsbKindAuto
    }

    private fun bindSwitch(id: Int, key: String, default: Boolean) {
        val prefs = SessionUi.prefs(this)
        val switch = findViewById<MaterialSwitch>(id)
        switch.isChecked = prefs.getBoolean(key, default)
        switch.setOnCheckedChangeListener { _, checked ->
            prefs.edit().putBoolean(key, checked).apply()
        }
    }

    /** The settings, permissions or battery panel of a step, if it has one. */
    private fun showPanel(step: Step) {
        val tag = when (step) {
            Step.SCREEN, Step.KEYS, Step.MACRO, Step.TOUCHPAD, Step.DECK, Step.PERMISSIONS, Step.BATTERY -> step.name
            else -> null
        }
        show(R.id.guideSettings, tag != null)
        val manager = supportFragmentManager
        val current = manager.findFragmentById(R.id.guideSettings)
        if (tag == null) {
            if (current != null) manager.beginTransaction().remove(current).commitNowAllowingStateLoss()
            return
        }
        if (current?.tag == tag) return
        val fragment = when (step) {
            Step.SCREEN -> GuideSettingsFragment.newInstance(R.xml.prefs_guide_display)
            Step.KEYS -> GuideSettingsFragment.newInstance(R.xml.prefs_guide_keyboard)
            Step.MACRO -> GuideSettingsFragment.newInstance(R.xml.prefs_guide_macro)
            Step.TOUCHPAD -> GuideSettingsFragment.newInstance(R.xml.prefs_guide_touchpad)
            Step.DECK -> GuideSettingsFragment.newInstance(R.xml.prefs_guide_deck)
            Step.BATTERY -> GuideSettingsFragment.newInstance(R.xml.prefs_guide_battery)
            else -> PermissionsFragment()
        }
        manager.beginTransaction().replace(R.id.guideSettings, fragment, tag).commitNowAllowingStateLoss()
    }

    private fun render() {
        val step = steps[index]
        showPanel(step)
        Backdrop.show(this, step.backdrop)
        findViewById<TextView>(R.id.guideStep).text =
            getString(R.string.guide_step, index + 1, steps.size)
        findViewById<LinearProgressIndicator>(R.id.guideProgress)
            .setProgressCompat((index + 1) * 100 / steps.size, true)
        findViewById<TextView>(R.id.guideTitle).setText(step.title)
        findViewById<TextView>(R.id.guideBody).setText(step.body)

        val icon = findViewById<ImageView>(R.id.guideIcon)
        val mark = findViewById<View>(R.id.guideMark)
        if (step.icon == 0) {
            icon.visibility = View.GONE
            mark.visibility = View.VISIBLE
        } else {
            mark.visibility = View.GONE
            icon.visibility = View.VISIBLE
            icon.setImageResource(step.icon)
        }

        show(R.id.guideConnect, step == Step.CONNECT)
        show(R.id.guidePen, step == Step.PEN)
        show(R.id.guideComfort, step == Step.COMFORT)

        val usb = SessionUi.isUsbMode(this)
        val kind = SessionUi.usbKind(this)
        val usbAdb = usb && kind == ConnectionSettings.USB_ADB
        val tether = usb && kind == ConnectionSettings.USB_TETHER
        // With USB tethering the cable is a network, and the PC dials the address on it.
        val addresses = if (tether) {
            listOfNotNull(com.supermarsx.uberdisplay.transport.UsbTether.current()?.address)
        } else {
            SessionUi.addresses(this)
        }
        val wantsAddress = (step == Step.CONNECT || step == Step.DONE) && (!usb || tether)
        show(R.id.guideAddressBox, wantsAddress)
        if (wantsAddress) {
            findViewById<TextView>(R.id.guideAddress).text = when {
                addresses.isNotEmpty() -> addresses.joinToString("\n")
                tether -> getString(R.string.address_tether_off)
                else -> getString(R.string.address_none)
            }
            findViewById<TextView>(R.id.guideAddressPort).text = when {
                addresses.isNotEmpty() -> getString(R.string.address_port, SessionUi.port(this))
                tether -> getString(R.string.address_usb_tether_off_hint)
                else -> getString(R.string.address_none_hint)
            }
        }
        findViewById<TextView>(R.id.guideModeHint).setText(
            when {
                !usb -> R.string.address_hint
                tether -> R.string.address_usb_tether_hint
                kind == ConnectionSettings.USB_ACCESSORY -> R.string.address_usb_direct_hint
                else -> R.string.address_usb_hint
            }
        )
        show(R.id.guideUsbKindBox, usb)
        if (usb) {
            // Home or Settings may have changed it while the guide was in the background.
            val group = findViewById<MaterialButtonToggleGroup>(R.id.guideUsbKind)
            val button = usbKindButton(kind)
            if (group.checkedButtonId != button) group.check(button)
        }
        // Announcing is for the network routes; debugging and direct USB use the cable alone.
        // Always shown; over the debugging bridge and direct USB there is no network to
        // announce on, so the switch is disabled rather than hidden.
        show(R.id.guideDiscoveryBox, step == Step.CONNECT)
        findViewById<View>(R.id.guideDiscovery).isEnabled = !usb || tether

        show(R.id.guidePair, !usb)
        // Developer options only matter for the debugging route.
        show(R.id.guideUsbCheck, step == Step.CONNECT && usbAdb)
        if (step == Step.CONNECT && usbAdb) {
            findViewById<TextView>(R.id.guideUsbStatus).text = UsbCheck.describe(this)
        }
        if (step == Step.PEN) renderMicrophone()
        if (step == Step.DONE) {
            findViewById<TextView>(R.id.guideBody).setText(
                if (usb) R.string.guide_done_body_usb else R.string.guide_done_body
            )
        }

        findViewById<View>(R.id.guideBack).visibility = if (index == 0) View.GONE else View.VISIBLE
        findViewById<View>(R.id.guideSkip).visibility =
            if (index == steps.lastIndex) View.INVISIBLE else View.VISIBLE
        findViewById<MaterialButton>(R.id.guideNext).setText(
            if (index == steps.lastIndex) R.string.guide_finish else R.string.guide_next
        )
    }

    private fun renderMicrophone() {
        val granted = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        val allow = findViewById<MaterialButton>(R.id.guidePenAllow)
        val status = findViewById<TextView>(R.id.guidePenStatus)
        allow.isEnabled = !granted
        when {
            granted -> {
                allow.setText(R.string.guide_pen_granted)
                status.text = ""
            }
            micAsked -> {
                allow.setText(R.string.guide_pen_allow)
                status.setText(R.string.guide_pen_denied)
            }
            else -> {
                allow.setText(R.string.guide_pen_allow)
                status.text = ""
            }
        }
    }

    private fun show(id: Int, visible: Boolean) {
        findViewById<View>(id).visibility = if (visible) View.VISIBLE else View.GONE
    }

    private fun finishGuide() {
        SessionUi.prefs(this).edit().putBoolean(PREF_DONE, true).apply()
        // When replayed from Settings or Home the app is already underneath.
        if (!alreadyDone) {
            startActivity(
                Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP)
            )
        }
        finish()
    }

    override fun onResume() {
        super.onResume()
        // Coming back from pen settings or Android's permission screen.
        findViewById<MaterialSwitch>(R.id.guidePenSession).isChecked =
            SessionUi.prefs(this).getBoolean("sonarpen_session", false)
        render()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putInt(KEY_INDEX, index)
        outState.putBoolean(KEY_MIC_ASKED, micAsked)
        super.onSaveInstanceState(outState)
    }

    companion object {
        const val PREF_DONE = "onboarding_done"
        private const val KEY_INDEX = "guide_index"
        private const val KEY_MIC_ASKED = "guide_mic_asked"
    }
}
