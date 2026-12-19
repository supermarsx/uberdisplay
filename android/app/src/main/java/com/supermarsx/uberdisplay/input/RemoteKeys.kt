package com.supermarsx.uberdisplay.input

import android.view.InputDevice
import android.view.KeyEvent
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.transport.HostSession
import com.supermarsx.uberdisplay.transport.TransportStatus
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit

/**
 * Sends key presses to the host, but only while a host is really connected, and keeps the
 * ledger of what is down on the PC: every key pressed from this device, whichever screen or
 * keyboard pressed it, can be let go from here ([releaseAll]) when the screen goes away.
 *
 * While a key is held, a host that takes them gets a keep-alive for it every
 * [KEEP_ALIVE_MS], so its key watchdog lets go only of keys whose device went quiet.
 */
object RemoteKeys {
    /** How often a held key is confirmed; well inside the host's shortest watchdog time (1 s minimum, 10 s by default). */
    const val KEEP_ALIVE_MS = 2_500L

    private val sender = InputSenderStub()
    private val ledger = KeyLedger()
    private val keepAlive: ScheduledExecutorService by lazy {
        Executors.newSingleThreadScheduledExecutor { runnable ->
            Thread(runnable, "key-keepalive").apply { isDaemon = true }
        }.also { it.scheduleWithFixedDelay({ confirmHeld() }, KEEP_ALIVE_MS, KEEP_ALIVE_MS, TimeUnit.MILLISECONDS) }
    }

    /**
     * Returns false when no host is connected, in which case nothing is queued. A release of a
     * key this device does not hold on the PC is not sent.
     */
    fun send(keyCode: Int, down: Boolean): Boolean {
        if (!down) {
            if (!ledger.up(keyCode)) return TransportStatus.tcpActive
            if (!TransportStatus.tcpActive) return false
            sender.sendKey(keyCode, false)
            return true
        }
        if (!TransportStatus.tcpActive) return false
        ledger.down(keyCode)
        keepAlive
        sender.sendKey(keyCode, true)
        return true
    }

    /** True while this device holds [keyCode] down on the PC. */
    fun isHeld(keyCode: Int): Boolean = ledger.isHeld(keyCode)

    /** Lets go on the PC of every key this device holds there, modifiers last. */
    fun releaseAll() {
        val keys = ledger.takeAll()
        if (!TransportStatus.tcpActive) return
        for (code in keys) sender.sendKey(code, false)
    }

    /**
     * The link went: the host has let go of this device's keys itself, and a release queued
     * now would only reach the next link. Nothing is sent.
     */
    fun linkLost() {
        ledger.takeAll()
    }

    private fun confirmHeld() {
        try {
            val flags = HostSession.hostCapFlags ?: return
            if (flags and DeviceProtocol.CAP_FLAG_KEY_KEEPALIVE == 0 || !TransportStatus.tcpActive) return
            for (code in ledger.held()) sender.sendKeyAlive(code)
        } catch (e: RuntimeException) {
            android.util.Log.e("RemoteKeys", "keep-alive failed", e)
        }
    }

    /**
     * True for keys typed on a real keyboard attached to this device. The device's own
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
