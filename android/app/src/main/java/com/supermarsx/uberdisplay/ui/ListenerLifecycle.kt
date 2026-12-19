package com.supermarsx.uberdisplay.ui

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.HostSession
import com.supermarsx.uberdisplay.transport.TransportStatus

/**
 * Keeps the listener running whenever the app is in front, so a PC can connect from Home
 * and not only while a session screen is open. In the background it keeps running while a
 * PC is connected or when "keep listening" is on, and otherwise stops (after the grace
 * period, if one is set). Also opens Second screen when a PC that connected elsewhere in
 * the app starts streaming.
 */
object ListenerLifecycle : Application.ActivityLifecycleCallbacks {
    /** What the decision depends on, as plain values. */
    data class Inputs(
        /** The setup guide has been finished; nothing listens before that. */
        val setupDone: Boolean,
        /** At least one screen of the app is visible. */
        val foreground: Boolean,
        /** A PC is connected right now. */
        val linked: Boolean,
        /** The user paused listening on a session screen. */
        val paused: Boolean,
        /** Listening was stopped because no PC connected for the time set under Battery. */
        val idleStopped: Boolean = false,
        /** "Keep listening" (`connection_auto_listen`). */
        val keepListening: Boolean,
        /** Seconds to keep listening after leaving (`connection_grace`). */
        val graceSec: Int
    )

    enum class Action {
        /** Make sure the listener runs. */
        LISTEN,

        /** Leave things as they are; asked again when the PC disconnects. */
        KEEP,

        /** Stop once the grace period is over, unless something changes first. */
        STOP_AFTER_GRACE,

        STOP
    }

    fun decide(inputs: Inputs): Action = when {
        !inputs.setupDone -> Action.KEEP
        inputs.paused || inputs.idleStopped -> Action.STOP
        inputs.foreground -> Action.LISTEN
        // Never cut a running session because the app left the screen.
        inputs.linked -> Action.KEEP
        inputs.keepListening -> Action.LISTEN
        inputs.graceSec > 0 -> Action.STOP_AFTER_GRACE
        else -> Action.STOP
    }

    /** What to do when the PC sends a video `Configure`. */
    enum class StreamAction { NOTHING, OPEN_SCREEN, ASK }

    fun onStreamStart(
        hasPicture: Boolean,
        foreground: Boolean,
        screenOpen: Boolean,
        autoOpen: Boolean
    ): StreamAction = when {
        // "No video" configures, a screen that is already showing it, or an app that is not
        // in front (Android does not let it open a screen from the background).
        !hasPicture || screenOpen || !foreground -> StreamAction.NOTHING
        autoOpen -> StreamAction.OPEN_SCREEN
        else -> StreamAction.ASK
    }

    const val KEY_AUTO_OPEN = "session_auto_open"

    // Lazy so the decisions above can be tested without Android.
    private val handler by lazy { Handler(Looper.getMainLooper()) }
    private var app: Application? = null
    private var started = 0
    private var front: Activity? = null
    private var mirrorsOpen = 0
    private var asked = false
    private val evaluateLater = Runnable { evaluate() }
    private val graceOver = Runnable {
        if (started == 0 && !TransportStatus.tcpActive) SessionUi.stop()
    }

    /** True after listening stopped for lack of a PC; cleared by [listenAgain]. */
    @Volatile
    var idleStopped = false
        private set

    /** Minutes the last idle stop waited, for the Home text. */
    @Volatile
    var idleStopMinutes = 0
        private set

    private var waitingSince = 0L
    private val idleCheck = Runnable { checkIdle() }

    private fun checkIdle() {
        val context = app ?: return
        val settings = com.supermarsx.uberdisplay.power.BatterySaver.settings(context)
        val waited = android.os.SystemClock.elapsedRealtime() - waitingSince
        if (waitingSince != 0L &&
            com.supermarsx.uberdisplay.power.BatteryPolicy.idleStopDue(settings, TransportStatus.tcpActive, waited)
        ) {
            Diagnostics.logInfo("listener_idle_stop minutes=${settings.idleStopMin}")
            idleStopped = true
            idleStopMinutes = settings.idleStopMin
            waitingSince = 0L
        }
        evaluate()
    }

    /** The person asked for listening again (opened the app or a session screen). */
    fun listenAgain() {
        idleStopped = false
        waitingSince = 0L
    }

    fun install(application: Application) {
        if (app != null) return
        app = application
        application.registerActivityLifecycleCallbacks(this)
        HostSession.onEnded = {
            handler.post { waitingSince = 0L }
            schedule()
        }
        HostSession.onVideoConfigure = { packet -> handler.post { streamStarted(packet) } }
    }

    /** Applies [decide] now. Main thread. */
    fun evaluate() {
        val context = app ?: return
        val prefs = SessionUi.prefs(context)
        val inputs = Inputs(
            setupDone = prefs.getBoolean(OnboardingActivity.PREF_DONE, false),
            foreground = started > 0,
            linked = TransportStatus.tcpActive,
            paused = SessionUi.paused,
            idleStopped = idleStopped,
            keepListening = prefs.getBoolean("connection_auto_listen", false),
            graceSec = prefs.getString("connection_grace", "0")?.toIntOrNull() ?: 0
        )
        handler.removeCallbacks(graceOver)
        handler.removeCallbacks(idleCheck)
        when (decide(inputs)) {
            Action.LISTEN -> {
                SessionUi.ensureStarted(context)
                if (!inputs.linked) {
                    if (waitingSince == 0L) waitingSince = android.os.SystemClock.elapsedRealtime()
                    handler.postDelayed(idleCheck, IDLE_CHECK_MS)
                } else {
                    waitingSince = 0L
                }
            }
            Action.KEEP -> Unit
            Action.STOP_AFTER_GRACE -> handler.postDelayed(graceOver, inputs.graceSec * 1000L)
            Action.STOP -> SessionUi.stop()
        }
    }

    /** Evaluates shortly, so a rotation or a move between two screens is not a "left the app". */
    fun schedule() {
        handler.removeCallbacks(evaluateLater)
        handler.postDelayed(evaluateLater, SETTLE_MS)
    }

    private fun streamStarted(packet: Packet.Configure) {
        val context = app ?: return
        val autoOpen = SessionUi.prefs(context).getBoolean(KEY_AUTO_OPEN, true)
        val hasPicture = packet.width > 0 && packet.height > 0
        if (!hasPicture) asked = false
        when (onStreamStart(hasPicture, started > 0, mirrorsOpen > 0, autoOpen)) {
            StreamAction.NOTHING -> Unit
            StreamAction.OPEN_SCREEN -> {
                Diagnostics.logInfo("stream_started opening_second_screen")
                val from = front
                val intent = Intent(context, MirrorActivity::class.java)
                if (from != null) from.startActivity(intent) else context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
            StreamAction.ASK -> {
                val from = front ?: return
                // Once per stream, not once per Configure.
                if (asked || from.isFinishing) return
                asked = true
                MaterialAlertDialogBuilder(from)
                    .setTitle(R.string.stream_prompt_title)
                    .setMessage(R.string.stream_prompt_message)
                    .setPositiveButton(R.string.stream_prompt_open) { _, _ ->
                        from.startActivity(Intent(from, MirrorActivity::class.java))
                    }
                    .setNegativeButton(R.string.stream_prompt_dismiss, null)
                    .show()
            }
        }
    }

    override fun onActivityStarted(activity: Activity) {
        // Coming back to the app, or opening a session screen, asks for listening again.
        if (started == 0 || isSessionScreen(activity)) listenAgain()
        started++
        if (activity is MirrorActivity) mirrorsOpen++
        schedule()
    }

    override fun onActivityStopped(activity: Activity) {
        started = (started - 1).coerceAtLeast(0)
        if (activity is MirrorActivity) mirrorsOpen = (mirrorsOpen - 1).coerceAtLeast(0)
        schedule()
    }

    override fun onActivityResumed(activity: Activity) {
        front = activity
    }

    override fun onActivityPaused(activity: Activity) {
        if (front === activity) front = null
    }

    override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
    override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
    override fun onActivityDestroyed(activity: Activity) = Unit

    private fun isSessionScreen(activity: Activity) =
        activity is MirrorActivity || activity is KeyboardActivity || activity is MacroDeckActivity

    private const val IDLE_CHECK_MS = 30_000L

    /** Longer than a rotation or a screen change takes. */
    private const val SETTLE_MS = 700L
}
