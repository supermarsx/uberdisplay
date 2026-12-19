package com.supermarsx.uberdisplay.diagnostics

import android.os.Bundle
import androidx.appcompat.app.AppCompatActivity
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.ui.Backdrop

/**
 * What the app and the device are doing right now, in sections that refresh while the screen
 * is visible, with the event log and a report to copy or share. Opened from Settings; a
 * running session shows the same panel as [DiagnosticsDialog] so the session stays up.
 */
class DiagnosticsActivity : AppCompatActivity() {
    private lateinit var panel: DiagnosticsPanel

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_diagnostics)
        Backdrop.install(this, R.drawable.bg_settings)
        panel = DiagnosticsPanel(findViewById(android.R.id.content)) { finish() }
        panel.includeAddresses = savedInstanceState?.getBoolean(KEY_INCLUDE) ?: false
    }

    override fun onStart() {
        super.onStart()
        panel.start()
    }

    override fun onStop() {
        super.onStop()
        panel.stop()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putBoolean(KEY_INCLUDE, panel.includeAddresses)
        super.onSaveInstanceState(outState)
    }

    private companion object {
        const val KEY_INCLUDE = "include_ids"
    }
}
