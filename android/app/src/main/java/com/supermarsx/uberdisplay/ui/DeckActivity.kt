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
import com.google.android.material.button.MaterialButton
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.RemoteKeys
import com.supermarsx.uberdisplay.settings.SettingsActivity
import com.supermarsx.uberdisplay.sync.DeviceSync
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * Keyboard and touchpad: the device as a laptop-style input deck for the PC, keyboard and
 * touchpad on one screen. No picture is shown or needed, so it works over every transport.
 */
class DeckActivity : AppCompatActivity() {
    private lateinit var panel: DeckPanel
    private lateinit var dot: View
    private lateinit var status: TextView
    private lateinit var edit: MaterialButton
    private var notSentUntil = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppServices.init(this)
        setContentView(R.layout.activity_deck)

        dot = findViewById(R.id.deckDot)
        status = findViewById(R.id.deckStatus)
        edit = findViewById(R.id.deckEdit)
        panel = DeckPanel(findViewById(R.id.deckContainer))
        panel.onKeyNotSent = {
            // Stays up for a moment; the status line is otherwise redrawn twice a second.
            notSentUntil = android.os.SystemClock.uptimeMillis() + NOT_SENT_MS
            status.setText(R.string.keyboard_not_connected)
        }
        panel.onEditingChanged = { renderEdit() }

        findViewById<View>(R.id.deckHelp).setOnClickListener {
            MaterialAlertDialogBuilder(this)
                .setTitle(R.string.deck_help_title)
                .setMessage(R.string.deck_help_text)
                .setPositiveButton(android.R.string.ok, null)
                .show()
        }
        SessionUi.bindRotate(this, findViewById(R.id.deckRotate))
        edit.setOnClickListener { panel.editLayout() }
        findViewById<View>(R.id.deckLayout).setOnClickListener { pickPreset() }
        findViewById<View>(R.id.deckSettings).setOnClickListener {
            startActivity(
                Intent(this, SettingsActivity::class.java).putExtra(SettingsActivity.EXTRA_TAB, R.xml.prefs_input)
            )
        }
        findViewById<View>(R.id.deckClose).setOnClickListener { finish() }
        com.supermarsx.uberdisplay.feedback.KeyFeedback.bindControls(findViewById<View>(R.id.deckClose).parent as? View)
        // The Keyboard mode's painting until this mode has one of its own.
        Backdrop.install(this, R.drawable.bg_keyboard)
    }

    private fun pickPreset() {
        val values = resources.getStringArray(R.array.deck_preset_values)
        val prefs = SessionUi.prefs(this)
        val current = values.indexOf(prefs.getString("deck_preset", "below"))
        MaterialAlertDialogBuilder(this)
            .setTitle(R.string.pref_deck_preset)
            .setSingleChoiceItems(R.array.deck_preset_entries, current) { dialog, which ->
                prefs.edit().putString("deck_preset", values[which]).apply()
                panel.stopEditing()
                panel.applyPrefs()
                dialog.dismiss()
            }
            .show()
    }

    private fun renderEdit() {
        edit.setText(if (panel.isEditing) R.string.frame_done else R.string.deck_edit_layout)
    }

    override fun onConfigurationChanged(newConfig: android.content.res.Configuration) {
        super.onConfigurationChanged(newConfig)
        // Each orientation has its own Custom frames; the editor follows the new one.
        panel.keyboard.post { panel.relayout() }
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
                    if (last == SessionUi.Link.LINKED && link != SessionUi.Link.LINKED) panel.linkLost()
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
        panel.applyPrefs()
        renderEdit()
    }

    override fun onPause() {
        super.onPause()
        releaseKeys()
    }

    override fun onStop() {
        super.onStop()
        DeviceSync.removeAppliedListener(profileApplied)
        panel.release()
        // A theme change rebuilds this screen; the PC stays connected through it.
        if (!isChangingConfigurations) SessionUi.release(this)
    }

    // A profile pushed by the PC while the screen is open.
    private val profileApplied: (Set<String>) -> Unit = { changed ->
        panel.applyPrefs()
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
        panel.release()
        RemoteKeys.releaseAll()
    }

    private fun render(link: SessionUi.Link) {
        SessionUi.setDot(dot, link)
        val linked = link == SessionUi.Link.LINKED
        // The pad half is shown, dimmed and with the reason, when the PC cannot take it.
        val padUnavailable = panel.renderAvailability(linked)
        if (!linked && android.os.SystemClock.uptimeMillis() < notSentUntil) return
        status.text = when {
            padUnavailable -> getString(R.string.deck_pad_unavailable)
            linked -> SessionUi.withHost(this, getString(R.string.deck_connected))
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

    private companion object {
        const val NOT_SENT_MS = 2_000L
    }
}
