package com.supermarsx.uberdisplay.ui

import com.supermarsx.uberdisplay.R

/**
 * Every permission and special access the app can use, as plain data: what it is for,
 * whether the app needs it, its state and what the button does. Built from [Facts] so the
 * list can be tested without a device; [PermissionsFragment] gathers the facts and shows it.
 */
object PermissionList {
    enum class State {
        ALLOWED,
        NOT_ALLOWED,

        /** This Android version, or this device, has nothing to allow. */
        NOT_NEEDED,

        /** Given by the system at the moment it is needed; nothing to do beforehand. */
        WHEN_USED
    }

    enum class Action {
        NONE,

        /** Ask with the system's permission dialog. */
        REQUEST,

        /** The dialog can no longer be shown: open the app's page in the system settings. */
        APP_SETTINGS,

        /** Open the system's battery optimisation list. */
        BATTERY_SETTINGS
    }

    enum class Id { NETWORK, VIBRATE, MICROPHONE, CAMERA, USB_ACCESSORY, BATTERY, PEN_CALIBRATION }

    data class Facts(
        val microphoneGranted: Boolean,
        /** The system dialog for the microphone was refused for good. */
        val microphoneBlocked: Boolean = false,
        val cameraGranted: Boolean,
        val cameraBlocked: Boolean = false,
        val hasCamera: Boolean = true,
        /** The device supports USB accessory mode at all. */
        val accessorySupported: Boolean,
        /** A PC has opened the direct USB link and the system allowed the app to use it. */
        val accessoryGranted: Boolean,
        /** Android has battery optimisation (6.0 and later). */
        val batteryApplies: Boolean,
        val batteryExempt: Boolean,
        /** The SonarPen calibration app is installed. */
        val calibrationAppInstalled: Boolean,
        /** The device has a vibration motor. */
        val hasVibrator: Boolean = true
    )

    data class Row(
        val id: Id,
        val title: Int,
        val purpose: Int,
        /** True only where the app cannot do its job without it. */
        val required: Boolean,
        val state: State,
        val action: Action,
        /** The manifest permission behind a [Action.REQUEST], if any. */
        val permission: String? = null
    )

    const val MICROPHONE = "android.permission.RECORD_AUDIO"
    const val CAMERA = "android.permission.CAMERA"

    private fun runtime(granted: Boolean, blocked: Boolean): Pair<State, Action> = when {
        granted -> State.ALLOWED to Action.NONE
        blocked -> State.NOT_ALLOWED to Action.APP_SETTINGS
        else -> State.NOT_ALLOWED to Action.REQUEST
    }

    fun rows(facts: Facts): List<Row> {
        val (micState, micAction) = runtime(facts.microphoneGranted, facts.microphoneBlocked)
        val (camState, camAction) =
            if (!facts.hasCamera) State.NOT_NEEDED to Action.NONE
            else runtime(facts.cameraGranted, facts.cameraBlocked)
        return listOf(
            // Given at install on every Android version; there is nothing to ask.
            Row(Id.NETWORK, R.string.perm_network, R.string.perm_network_purpose, true, State.ALLOWED, Action.NONE),
            // Also given at install. Only for feedback, so never required.
            Row(
                Id.VIBRATE, R.string.perm_vibrate, R.string.perm_vibrate_purpose, false,
                if (facts.hasVibrator) State.ALLOWED else State.NOT_NEEDED, Action.NONE
            ),
            Row(
                Id.MICROPHONE, R.string.perm_microphone, R.string.perm_microphone_purpose,
                false, micState, micAction, MICROPHONE
            ),
            Row(Id.CAMERA, R.string.perm_camera, R.string.perm_camera_purpose, false, camState, camAction, CAMERA),
            Row(
                Id.USB_ACCESSORY, R.string.perm_usb, R.string.perm_usb_purpose, false,
                when {
                    !facts.accessorySupported -> State.NOT_NEEDED
                    facts.accessoryGranted -> State.ALLOWED
                    else -> State.WHEN_USED
                },
                Action.NONE
            ),
            Row(
                Id.BATTERY, R.string.perm_battery, R.string.perm_battery_purpose, false,
                when {
                    !facts.batteryApplies -> State.NOT_NEEDED
                    facts.batteryExempt -> State.ALLOWED
                    else -> State.NOT_ALLOWED
                },
                if (facts.batteryApplies) Action.BATTERY_SETTINGS else Action.NONE
            ),
            Row(
                Id.PEN_CALIBRATION, R.string.perm_calibration, R.string.perm_calibration_purpose, false,
                if (facts.calibrationAppInstalled) State.ALLOWED else State.NOT_NEEDED,
                Action.NONE
            )
        )
    }

    fun stateText(state: State): Int = when (state) {
        State.ALLOWED -> R.string.perm_state_allowed
        State.NOT_ALLOWED -> R.string.perm_state_not_allowed
        State.NOT_NEEDED -> R.string.perm_state_not_needed
        State.WHEN_USED -> R.string.perm_state_when_used
    }

    fun actionText(row: Row): Int? = when (row.action) {
        Action.NONE -> null
        Action.REQUEST -> R.string.perm_action_allow
        Action.APP_SETTINGS -> R.string.perm_action_app_settings
        Action.BATTERY_SETTINGS -> R.string.perm_action_battery
    }
}
