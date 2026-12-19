package com.supermarsx.uberdisplay.ui

import android.content.Intent
import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.PcKeyboardView
import com.supermarsx.uberdisplay.input.RemoteKeys
import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.TouchpadLink
import com.supermarsx.uberdisplay.input.touchpad.TouchpadView
import com.supermarsx.uberdisplay.settings.SettingsActivity
import com.supermarsx.uberdisplay.sync.DeviceSync
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** Turns the whole screen into a touchpad for the PC. No picture is shown or needed. */
class TouchpadActivity : AppCompatActivity() {
    private lateinit var pad: TouchpadView
    private lateinit var keyboard: PcKeyboardView
    private lateinit var frame: KeyboardFrame
    private lateinit var padFrame: TouchpadFrame
    private lateinit var resize: View
    private lateinit var dot: View
    private lateinit var status: TextView
    private lateinit var feedback: TouchFeedbackView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppServices.init(this)
        setContentView(R.layout.activity_touchpad)

        pad = findViewById(R.id.touchpadView)
        keyboard = findViewById(R.id.touchpadKeyboard)
        resize = findViewById(R.id.touchpadKeysResize)
        dot = findViewById(R.id.touchpadDot)
        status = findViewById(R.id.touchpadStatus)
        // Touch feedback: marks on the device only. Everything on the pad goes to a PC that
        // is connected and supports the touchpad, whatever the Second screen's Input switches say.
        feedback = findViewById(R.id.touchpadFeedback)
        // Beside a pad that does not fill the screen nothing is sent.
        feedback.isSent = TouchFeedbackView.SentTest { x, y, _ ->
            feedback.inside(x, y) && pad.accepts(x, y) && TouchpadLink.ready()
        }
        applyFeedback()

        keyboard.listener = PcKeyboardView.Listener { code, down -> RemoteKeys.send(code, down) }
        // The same frame as the keyboard over the Second screen, so it is set up once.
        frame = KeyboardFrame(findViewById(R.id.touchpadContainer), keyboard, "kbd_overlay", 46)
        findViewById<View>(R.id.touchpadKeys).setOnClickListener { toggleKeyboard() }
        // A gesture on the pad set to show the keyboard does it here; this screen has no session menu.
        pad.onLocalAction = { action ->
            if (action == com.supermarsx.uberdisplay.input.gestures.GestureAction.Keyboard) toggleKeyboard()
        }
        resize.setOnClickListener {
            padFrame.hideEditor()
            frame.toggleEditor()
        }
        // The pad's own size and position, one saved layout per orientation.
        padFrame = TouchpadFrame(findViewById(R.id.touchpadContainer), pad, PadFrameKeys.FULL_SCREEN)
        findViewById<View>(R.id.touchpadLayoutEdit).setOnClickListener {
            frame.hideEditor()
            padFrame.toggleEditor()
        }
        findViewById<View>(R.id.touchpadHelp).setOnClickListener {
            MaterialAlertDialogBuilder(this)
                .setTitle(R.string.touchpad_help_title)
                .setMessage(R.string.touchpad_help_text)
                .setPositiveButton(android.R.string.ok, null)
                .show()
        }
        findViewById<View>(R.id.touchpadSettings).setOnClickListener {
            startActivity(
                Intent(this, SettingsActivity::class.java).putExtra(SettingsActivity.EXTRA_TAB, R.xml.prefs_input)
            )
        }
        SessionUi.bindRotate(this, findViewById(R.id.touchpadRotate))
        findViewById<View>(R.id.touchpadClose).setOnClickListener { finish() }
        com.supermarsx.uberdisplay.feedback.KeyFeedback.bindControls(findViewById<View>(R.id.touchpadClose).parent as? View)
        Backdrop.install(this, R.drawable.bg_keyboard)
    }

    /** "Show touch marks on the pad": the feedback overlay watches the pad only while it is on. */
    private fun applyFeedback() {
        val on = SessionUi.prefs(this).getBoolean("touchpad_feedback", true)
        feedback.visibility = if (on) View.VISIBLE else View.GONE
        if (on) {
            feedback.watch(pad)
        } else {
            pad.setOnTouchListener(null)
            pad.setOnHoverListener(null)
            feedback.clear()
        }
    }

    private fun toggleKeyboard() {
        val show = keyboard.visibility != View.VISIBLE
        if (!show) {
            keyboard.releaseAll()
            frame.hideEditor()
        }
        keyboard.visibility = if (show) View.VISIBLE else View.GONE
        resize.visibility = keyboard.visibility
        if (show) frame.apply()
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
                    // Losing the host means it has already released our buttons and keys.
                    if (last == SessionUi.Link.LINKED && link != SessionUi.Link.LINKED) {
                        keyboard.releaseAll()
                        padFrame.release()
                        pad.linkLost()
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
        keyboard.applyPrefs(SessionUi.prefs(this))
        pad.applyPrefs()
        padFrame.apply()
        feedback.applyPrefs(SessionUi.prefs(this))
        applyFeedback()
        if (keyboard.visibility == View.VISIBLE) frame.apply()
    }

    override fun onPause() {
        super.onPause()
        releaseKeys()
    }

    override fun onStop() {
        super.onStop()
        DeviceSync.removeAppliedListener(profileApplied)
        keyboard.releaseAll()
        padFrame.release()
        pad.release()
        // A theme change rebuilds this screen; the PC stays connected through it.
        if (!isChangingConfigurations) SessionUi.release(this)
    }

    // A profile pushed by the PC while the touchpad is open.
    private val profileApplied: (Set<String>) -> Unit = { changed ->
        keyboard.applyPrefs(SessionUi.prefs(this))
        pad.applyPrefs()
        padFrame.apply()
        applyFeedback()
        if (keyboard.visibility == View.VISIBLE) frame.apply()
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
        // A PC that has said what it supports and left the touchpad out.
        val unsupported = link == SessionUi.Link.LINKED && TouchpadLink.known() && !TouchpadLink.supported()
        pad.notice = if (unsupported) getString(R.string.touchpad_unsupported) else null
        status.text = when {
            unsupported -> getString(R.string.touchpad_unsupported)
            link == SessionUi.Link.LINKED -> SessionUi.withHost(this, getString(R.string.touchpad_connected))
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
