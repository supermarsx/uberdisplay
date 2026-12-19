package com.supermarsx.uberdisplay.ui

import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.sync.DeviceSync
import com.supermarsx.uberdisplay.input.PcKeyboardView
import com.supermarsx.uberdisplay.input.RemoteKeys
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** Turns the whole screen into a keyboard for the PC. */
class KeyboardActivity : AppCompatActivity() {
    private lateinit var keyboard: PcKeyboardView
    private lateinit var dot: View
    private lateinit var status: TextView
    private lateinit var frame: KeyboardFrame

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppServices.init(this)
        setContentView(R.layout.activity_keyboard)

        keyboard = findViewById(R.id.keyboardView)
        dot = findViewById(R.id.keyboardDot)
        status = findViewById(R.id.keyboardStatus)

        keyboard.listener = PcKeyboardView.Listener { code, down ->
            if (!RemoteKeys.send(code, down) && down) {
                status.setText(R.string.keyboard_not_connected)
            }
        }
        findViewById<View>(R.id.keyboardClose).setOnClickListener { finish() }
        frame = KeyboardFrame(findViewById(R.id.keyboardContainer), keyboard, "kbd_full", 100)
        findViewById<View>(R.id.keyboardResize).setOnClickListener { frame.toggleEditor() }
        SessionUi.bindRotate(this, findViewById(R.id.keyboardRotate))
        findViewById<View>(R.id.keyboardLayoutButton).setOnClickListener { pickLayout() }
        com.supermarsx.uberdisplay.feedback.KeyFeedback.bindControls(findViewById<View>(R.id.keyboardClose).parent as? View)
        Backdrop.install(this, R.drawable.bg_keyboard)
    }

    private fun pickLayout() {
        val values = resources.getStringArray(R.array.kbd_size_values)
        val prefs = SessionUi.prefs(this)
        val current = values.indexOf(prefs.getString("kbd_layout", "auto"))
        com.google.android.material.dialog.MaterialAlertDialogBuilder(this)
            .setTitle(R.string.pref_kbd_layout)
            .setSingleChoiceItems(R.array.kbd_size_entries, current) { dialog, which ->
                prefs.edit().putString("kbd_layout", values[which]).apply()
                keyboard.layoutMode = values[which]
                dialog.dismiss()
            }
            // The keyboard language: the legends have to match the layout the PC uses.
            .setNeutralButton(R.string.kbd_locale_button) { _, _ -> keyboard.showLayoutPicker() }
            .show()
    }

    override fun onConfigurationChanged(newConfig: android.content.res.Configuration) {
        super.onConfigurationChanged(newConfig)
        keyboard.post { frame.apply() }
    }

    override fun onUserInteraction() {
        super.onUserInteraction()
        com.supermarsx.uberdisplay.power.BatterySaver.userActive(this)
    }

    override fun onStart() {
        super.onStart()
        SessionUi.ensureStarted(this)
        DeviceSync.addAppliedListener(profileApplied)
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                var last: SessionUi.Link? = null
                while (isActive) {
                    val link = SessionUi.link()
                    // Losing the host means it has already released our keys.
                    if (last == SessionUi.Link.LINKED && link != SessionUi.Link.LINKED) {
                        keyboard.releaseAll()
                    }
                    last = link
                    render(link)
                    delay(500)
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        SessionUi.applyDisplayPrefs(this)
        val prefs = SessionUi.prefs(this)
        keyboard.applyPrefs(prefs)
        frame.apply()
    }

    override fun onPause() {
        super.onPause()
        releaseKeys()
    }

    override fun onStop() {
        super.onStop()
        DeviceSync.removeAppliedListener(profileApplied)
        keyboard.releaseAll()
        // A theme change rebuilds this screen; the PC stays connected through it.
        if (!isChangingConfigurations) SessionUi.release(this)
    }

    // A profile pushed by the PC while the keyboard is open.
    private val profileApplied: (Set<String>) -> Unit = { changed ->
        keyboard.applyPrefs(SessionUi.prefs(this))
        frame.apply()
        if (Backdrop.affectedBy(changed)) Backdrop.refresh(this)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) SessionUi.applyDisplayPrefs(this)
        // A dialog, the notification shade or another window took the keys: the key-up of a
        // key held now would go there, so everything is let go on the PC first.
        else releaseKeys()
    }

    /** Lets go on the PC of every key held from this screen or a keyboard attached to the device. */
    private fun releaseKeys() {
        keyboard.releaseAll()
        RemoteKeys.releaseAll()
    }

    private fun render(link: SessionUi.Link) {
        SessionUi.setDot(dot, link)
        status.text = when (link) {
            SessionUi.Link.LINKED -> SessionUi.withHost(this, getString(R.string.keyboard_connected))
            else -> SessionUi.waitingText(this)
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (SessionUi.prefs(this).getBoolean("input_hw_keyboard", true) &&
            RemoteKeys.isFromHardwareKeyboard(event) &&
            (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)
        ) {
            if (RemoteKeys.send(event.keyCode, event.action == KeyEvent.ACTION_DOWN)) return true
        }
        return super.dispatchKeyEvent(event)
    }
}
