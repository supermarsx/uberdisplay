package com.supermarsx.uberdisplay.ui

import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.widget.TextViewCompat
import androidx.fragment.app.Fragment
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.power.BatterySaver
import com.supermarsx.uberdisplay.transport.AccessoryLink

/**
 * The list of [PermissionList] rows with their live state and a button each. Used as a
 * step of the setup guide and as its own screen from Settings. Nothing here is forced: a
 * refusal is shown as "Not allowed" and the rest of the app carries on.
 */
class PermissionsFragment : Fragment() {
    private lateinit var list: LinearLayout

    /** Permissions refused in this screen; with no rationale left, the dialog is gone. */
    private val refused = HashSet<String>()
    private var asking: String? = null

    private val request = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        asking?.let { if (!granted) refused += it }
        asking = null
        render()
    }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        list = LinearLayout(requireContext()).apply {
            orientation = LinearLayout.VERTICAL
            val pad = dp(4)
            setPadding(pad, pad, pad, pad)
        }
        return ScrollView(requireContext()).apply {
            isFillViewport = true
            addView(list, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }
    }

    /** Also runs when coming back from a system settings screen. */
    override fun onResume() {
        super.onResume()
        render()
    }

    private fun granted(permission: String) =
        ContextCompat.checkSelfPermission(requireContext(), permission) == PackageManager.PERMISSION_GRANTED

    private fun blocked(permission: String) =
        permission in refused && !ActivityCompat.shouldShowRequestPermissionRationale(requireActivity(), permission)

    private fun facts(): PermissionList.Facts {
        val context = requireContext()
        val accessory = AccessoryLink.status(context)
        val calibration = try {
            context.packageManager.getPackageInfo("com.greenbulb.calibrate", 0)
            true
        } catch (e: PackageManager.NameNotFoundException) {
            false
        }
        return PermissionList.Facts(
            microphoneGranted = granted(PermissionList.MICROPHONE),
            microphoneBlocked = blocked(PermissionList.MICROPHONE),
            cameraGranted = granted(PermissionList.CAMERA),
            cameraBlocked = blocked(PermissionList.CAMERA),
            hasCamera = context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY),
            accessorySupported = accessory.supported,
            accessoryGranted = accessory.permission,
            batteryApplies = Build.VERSION.SDK_INT >= Build.VERSION_CODES.M,
            batteryExempt = BatterySaver.exempt(context),
            calibrationAppInstalled = calibration,
            hasVibrator = com.supermarsx.uberdisplay.feedback.KeyFeedback.support(context).hasVibrator
        )
    }

    private fun render() {
        if (!isAdded) return
        val context = requireContext()
        list.removeAllViews()
        for (row in PermissionList.rows(facts())) {
            val line = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(8), 0, dp(8))
            }
            val text = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
            text.addView(label(getString(row.title), R.style.TextAppearance_UD_Title))
            text.addView(label(getString(row.purpose), R.style.TextAppearance_UD_Body))
            val need = getString(if (row.required) R.string.perm_required else R.string.perm_optional)
            val state = label(
                getString(R.string.perm_state_line, need, getString(PermissionList.stateText(row.state))),
                R.style.TextAppearance_UD_Label
            )
            state.setTextColor(
                ContextCompat.getColor(
                    context,
                    when (row.state) {
                        PermissionList.State.ALLOWED -> R.color.ud_ok
                        PermissionList.State.NOT_ALLOWED -> if (row.required) R.color.ud_warn else R.color.ud_muted
                        else -> R.color.ud_muted
                    }
                )
            )
            text.addView(state)
            line.addView(text, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            PermissionList.actionText(row)?.let { actionText ->
                val button = MaterialButton(context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle)
                button.setText(actionText)
                button.setOnClickListener { run(row) }
                line.addView(
                    button,
                    LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT)
                        .apply { marginStart = dp(12) }
                )
            }
            list.addView(line)
        }
    }

    private fun run(row: PermissionList.Row) {
        val context = requireContext()
        when (row.action) {
            PermissionList.Action.REQUEST -> row.permission?.let {
                asking = it
                request.launch(it)
            }
            PermissionList.Action.APP_SETTINGS -> try {
                startActivity(
                    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + context.packageName))
                )
            } catch (e: RuntimeException) {
                // No such screen on this device; the state line already says "Not allowed".
            }
            PermissionList.Action.BATTERY_SETTINGS -> BatterySaver.openOptimisationSettings(context)
            PermissionList.Action.NONE -> Unit
        }
    }

    private fun label(value: String, appearance: Int) = TextView(requireContext()).apply {
        text = value
        TextViewCompat.setTextAppearance(this, appearance)
    }

    private fun dp(value: Int) = (value * resources.displayMetrics.density).toInt()
}
