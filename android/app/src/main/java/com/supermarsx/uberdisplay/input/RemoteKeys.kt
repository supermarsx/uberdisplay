package com.supermarsx.uberdisplay.input

import android.view.InputDevice
import android.view.KeyEvent
import com.supermarsx.uberdisplay.transport.TransportStatus

/** Sends key presses to the host, but only while a host is really connected. */
object RemoteKeys {
    private val sender = InputSenderStub()

    /** Returns false when no host is connected, in which case nothing is queued. */
    fun send(keyCode: Int, down: Boolean): Boolean {
        if (!TransportStatus.tcpActive) return false
        sender.sendKey(keyCode, down)
        return true
    }

    /**
     * True for keys typed on a real keyboard attached to this device. The tablet's own
     * buttons (back, volume, power) stay local so they keep working here.
     */
    fun isFromHardwareKeyboard(event: KeyEvent): Boolean {
        when (event.keyCode) {
            KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_HOME, KeyEvent.KEYCODE_APP_SWITCH,
            KeyEvent.KEYCODE_POWER, KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN,
            KeyEvent.KEYCODE_VOLUME_MUTE -> return false
        }
        val device = event.device ?: return false
        return !device.isVirtual &&
            device.keyboardType == InputDevice.KEYBOARD_TYPE_ALPHABETIC
    }
}
