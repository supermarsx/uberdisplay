package com.supermarsx.uberdisplay.ui

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.appcompat.app.AlertDialog
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.transport.ConnectionSettings
import com.supermarsx.uberdisplay.transport.HostApprovals

/**
 * Shows the "allow this PC?" question on whichever screen is in front when the Connection
 * setting is "only PCs I approve" and an unknown address connects.
 */
object HostApprovalPrompt : Application.ActivityLifecycleCallbacks {
    private val handler = Handler(Looper.getMainLooper())
    private var front: Activity? = null
    private var dialog: AlertDialog? = null
    private var shown: HostApprovals.Request? = null

    fun install(app: Application) {
        app.registerActivityLifecycleCallbacks(this)
        HostApprovals.onRequest = { handler.post { present() } }
    }

    private fun present() {
        val request = HostApprovals.pending
        if (request == null || request === shown) return
        val activity = front ?: return
        if (activity.isFinishing) return
        dismiss()
        shown = request
        val who = if (request.loopback) {
            activity.getString(R.string.approve_host_usb)
        } else {
            request.address
        }
        dialog = MaterialAlertDialogBuilder(activity)
            .setTitle(R.string.approve_host_title)
            .setMessage(activity.getString(R.string.approve_host_message, who))
            .setCancelable(false)
            .setPositiveButton(R.string.approve_host_always) { _, _ ->
                remember(activity, request.address)
                HostApprovals.answer(request, true)
            }
            .setNeutralButton(R.string.approve_host_once) { _, _ ->
                HostApprovals.answer(request, true)
            }
            .setNegativeButton(R.string.approve_host_deny) { _, _ ->
                HostApprovals.answer(request, false)
            }
            .setOnDismissListener {
                if (shown === request) {
                    shown = null
                    dialog = null
                }
            }
            .show()
        // Take the question down if the PC gives up or the wait runs out.
        handler.postDelayed({ if (shown === request) dismiss() }, HostApprovals.ASK_TIMEOUT_MS)
    }

    private fun remember(activity: Activity, address: String) {
        val prefs = SessionUi.prefs(activity)
        val approved = prefs.getStringSet(ConnectionSettings.KEY_APPROVED, emptySet()).orEmpty()
        prefs.edit().putStringSet(ConnectionSettings.KEY_APPROVED, approved + address).apply()
        AppServices.connectionController.configure(SessionUi.settings(activity))
    }

    private fun dismiss() {
        val open = dialog
        dialog = null
        shown = null
        runCatching { open?.dismiss() }
    }

    override fun onActivityResumed(activity: Activity) {
        front = activity
        present()
    }

    override fun onActivityPaused(activity: Activity) {
        if (front === activity) {
            // The question is asked again on the next screen while it is still pending.
            dismiss()
            front = null
        }
    }

    override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
    override fun onActivityStarted(activity: Activity) = Unit
    override fun onActivityStopped(activity: Activity) = Unit
    override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
    override fun onActivityDestroyed(activity: Activity) = Unit
}
