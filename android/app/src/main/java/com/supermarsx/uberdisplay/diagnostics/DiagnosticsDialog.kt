package com.supermarsx.uberdisplay.diagnostics

import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.appcompat.app.AppCompatDialogFragment
import androidx.fragment.app.FragmentManager
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.ui.Backdrop

/**
 * The diagnostics panel as a full-screen dialog over a session screen. A dialog leaves the
 * screen underneath running, so the listener, the decoder and its surface stay as they are
 * while they are being looked at; a separate screen would stop them.
 */
class DiagnosticsDialog : AppCompatDialogFragment() {
    private var panel: DiagnosticsPanel? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setStyle(STYLE_NORMAL, R.style.Theme_UberDisplay)
    }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        // The backdrop goes behind the content, which needs a frame to stack them in.
        val frame = FrameLayout(inflater.context)
        inflater.inflate(R.layout.activity_diagnostics, frame, true)
        Backdrop.install(frame, R.drawable.bg_settings)
        panel = DiagnosticsPanel(frame) { dismissAllowingStateLoss() }.also {
            it.includeAddresses = savedInstanceState?.getBoolean(KEY_INCLUDE) ?: false
        }
        return frame
    }

    override fun onStart() {
        super.onStart()
        dialog?.window?.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        panel?.start()
    }

    override fun onStop() {
        super.onStop()
        panel?.stop()
    }

    override fun onDestroyView() {
        super.onDestroyView()
        panel = null
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        panel?.let { outState.putBoolean(KEY_INCLUDE, it.includeAddresses) }
    }

    companion object {
        private const val TAG = "diagnostics"
        private const val KEY_INCLUDE = "include_ids"

        /** Shows the dialog unless it is already up. */
        fun show(manager: FragmentManager) {
            if (manager.isStateSaved || manager.findFragmentByTag(TAG) != null) return
            DiagnosticsDialog().show(manager, TAG)
        }
    }
}
