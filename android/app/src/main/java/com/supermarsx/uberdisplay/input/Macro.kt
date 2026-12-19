package com.supermarsx.uberdisplay.input

import android.os.Handler
import android.os.HandlerThread
import android.view.KeyEvent

/**
 * A shortcut written the way people say it: `Ctrl+Shift+Esc`, or several in a row separated
 * by commas: `Ctrl+C, Alt+Tab, Ctrl+V`. Each step is pressed in order and released in reverse.
 */
object Macro {
    private val names: Map<String, Int> = buildMap {
        put("ctrl", KeyEvent.KEYCODE_CTRL_LEFT)
        put("control", KeyEvent.KEYCODE_CTRL_LEFT)
        put("shift", KeyEvent.KEYCODE_SHIFT_LEFT)
        put("alt", KeyEvent.KEYCODE_ALT_LEFT)
        put("altgr", KeyEvent.KEYCODE_ALT_RIGHT)
        put("win", KeyEvent.KEYCODE_META_LEFT)
        put("meta", KeyEvent.KEYCODE_META_LEFT)
        put("super", KeyEvent.KEYCODE_META_LEFT)
        put("enter", KeyEvent.KEYCODE_ENTER)
        put("return", KeyEvent.KEYCODE_ENTER)
        put("tab", KeyEvent.KEYCODE_TAB)
        put("esc", KeyEvent.KEYCODE_ESCAPE)
        put("escape", KeyEvent.KEYCODE_ESCAPE)
        put("space", KeyEvent.KEYCODE_SPACE)
        put("backspace", KeyEvent.KEYCODE_DEL)
        put("del", KeyEvent.KEYCODE_FORWARD_DEL)
        put("delete", KeyEvent.KEYCODE_FORWARD_DEL)
        put("ins", KeyEvent.KEYCODE_INSERT)
        put("insert", KeyEvent.KEYCODE_INSERT)
        put("home", KeyEvent.KEYCODE_MOVE_HOME)
        put("end", KeyEvent.KEYCODE_MOVE_END)
        put("pgup", KeyEvent.KEYCODE_PAGE_UP)
        put("pageup", KeyEvent.KEYCODE_PAGE_UP)
        put("pgdn", KeyEvent.KEYCODE_PAGE_DOWN)
        put("pagedown", KeyEvent.KEYCODE_PAGE_DOWN)
        put("up", KeyEvent.KEYCODE_DPAD_UP)
        put("down", KeyEvent.KEYCODE_DPAD_DOWN)
        put("left", KeyEvent.KEYCODE_DPAD_LEFT)
        put("right", KeyEvent.KEYCODE_DPAD_RIGHT)
        put("prtsc", KeyEvent.KEYCODE_SYSRQ)
        put("printscreen", KeyEvent.KEYCODE_SYSRQ)
        put("menu", KeyEvent.KEYCODE_MENU)
        put("caps", KeyEvent.KEYCODE_CAPS_LOCK)
        put("capslock", KeyEvent.KEYCODE_CAPS_LOCK)
        put("volup", KeyEvent.KEYCODE_VOLUME_UP)
        put("voldown", KeyEvent.KEYCODE_VOLUME_DOWN)
        put("mute", KeyEvent.KEYCODE_VOLUME_MUTE)
        put("playpause", KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE)
        put("play", KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE)
        put("next", KeyEvent.KEYCODE_MEDIA_NEXT)
        put("prev", KeyEvent.KEYCODE_MEDIA_PREVIOUS)
        put("previous", KeyEvent.KEYCODE_MEDIA_PREVIOUS)
        put("stop", KeyEvent.KEYCODE_MEDIA_STOP)
        put("minus", KeyEvent.KEYCODE_MINUS)
        put("-", KeyEvent.KEYCODE_MINUS)
        put("equals", KeyEvent.KEYCODE_EQUALS)
        put("=", KeyEvent.KEYCODE_EQUALS)
        put("plus", KeyEvent.KEYCODE_EQUALS)
        put("comma", KeyEvent.KEYCODE_COMMA)
        put("period", KeyEvent.KEYCODE_PERIOD)
        put(".", KeyEvent.KEYCODE_PERIOD)
        put("slash", KeyEvent.KEYCODE_SLASH)
        put("/", KeyEvent.KEYCODE_SLASH)
        put("backslash", KeyEvent.KEYCODE_BACKSLASH)
        put("\\", KeyEvent.KEYCODE_BACKSLASH)
        put("semicolon", KeyEvent.KEYCODE_SEMICOLON)
        put(";", KeyEvent.KEYCODE_SEMICOLON)
        put("quote", KeyEvent.KEYCODE_APOSTROPHE)
        put("'", KeyEvent.KEYCODE_APOSTROPHE)
        put("grave", KeyEvent.KEYCODE_GRAVE)
        put("`", KeyEvent.KEYCODE_GRAVE)
        put("[", KeyEvent.KEYCODE_LEFT_BRACKET)
        put("]", KeyEvent.KEYCODE_RIGHT_BRACKET)
        for (c in 'a'..'z') put(c.toString(), KeyEvent.KEYCODE_A + (c - 'a'))
        for (d in 0..9) put(d.toString(), KeyEvent.KEYCODE_0 + d)
        for (f in 1..12) put("f$f", KeyEvent.KEYCODE_F1 + f - 1)
    }

    /** Returns the steps, or null when a key name is not recognised. Blank text is no steps. */
    fun parse(text: String): List<List<Int>>? {
        val steps = mutableListOf<List<Int>>()
        for (rawStep in text.split(',')) {
            val step = rawStep.trim()
            if (step.isEmpty()) continue
            val codes = mutableListOf<Int>()
            // "Ctrl++" style input is not supported; use the word "plus" instead.
            for (rawKey in step.split('+')) {
                val key = rawKey.trim().lowercase()
                if (key.isEmpty()) return null
                codes.add(names[key] ?: return null)
            }
            steps.add(codes)
        }
        return steps
    }

    fun isValid(text: String): Boolean = parse(text) != null

    // Created on first use so parsing stays usable without a running Android looper.
    private val handler by lazy {
        Handler(HandlerThread("macro").apply { start() }.looper)
    }

    /** Plays a shortcut on the host. Returns false if it is invalid or no host is connected. */
    fun run(text: String, send: (Int, Boolean) -> Boolean = RemoteKeys::send): Boolean {
        val steps = parse(text) ?: return false
        return runSteps(steps, send)
    }

    /** Plays [steps] (the keys of each pressed together) on the host, one after the other. */
    fun runSteps(steps: List<List<Int>>, send: (Int, Boolean) -> Boolean = RemoteKeys::send): Boolean {
        if (steps.isEmpty()) return false
        if (!com.supermarsx.uberdisplay.transport.TransportStatus.tcpActive) return false
        pendingRuns.incrementAndGet()
        handler.post {
            try {
                for (step in steps) {
                    for (code in step) send(code, true)
                    Thread.sleep(holdMs)
                    for (code in step.asReversed()) send(code, false)
                    Thread.sleep(gapMs)
                }
            } finally {
                pendingRuns.decrementAndGet()
            }
        }
        return true
    }

    private val pendingRuns = java.util.concurrent.atomic.AtomicInteger()

    /** True while a shortcut is still being played; a repeat waits rather than piling up. */
    val busy: Boolean get() = pendingRuns.get() > 0

    /** How long each step is held down, and the pause before the next (Input settings). */
    @Volatile
    var holdMs = 25L

    @Volatile
    var gapMs = 35L
}
