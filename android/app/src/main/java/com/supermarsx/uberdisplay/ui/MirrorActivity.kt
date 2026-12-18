package com.supermarsx.uberdisplay.ui

import android.content.Intent
import android.os.Bundle
import android.view.KeyEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.TextureView
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.actionmenu.ActionMenuRepository
import com.supermarsx.uberdisplay.actionmenu.ActionMenuSender
import com.supermarsx.uberdisplay.input.PcKeyboardView
import com.supermarsx.uberdisplay.media.DecoderStatus
import com.supermarsx.uberdisplay.media.VideoPhase
import com.supermarsx.uberdisplay.input.PointerRouter
import com.supermarsx.uberdisplay.input.RemoteKeys
import com.supermarsx.uberdisplay.sonarpen.SonarPenSession
import com.supermarsx.uberdisplay.transport.TransportOutbox
import com.supermarsx.uberdisplay.transport.TransportStatus
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class MirrorActivity : AppCompatActivity() {
    private val actionMenuSender = ActionMenuSender()

    private lateinit var waitingOverlay: View
    private lateinit var waitingSpinner: View
    private lateinit var waitingTitle: TextView
    private lateinit var waitingBody: TextView
    private lateinit var waitingAddress: TextView
    private lateinit var controlsPanel: View
    private lateinit var controlsHandle: MaterialButton
    private lateinit var sessionDot: View
    private lateinit var sessionStatus: TextView
    private lateinit var sessionToggle: MaterialButton
    private lateinit var infoBanner: TextView
    private lateinit var keyboard: PcKeyboardView
    private lateinit var router: PointerRouter
    private lateinit var frame: KeyboardFrame
    private lateinit var sonarPen: SonarPenSession
    private lateinit var resizeButton: View

    private var paused = false
    private var videoSeen = false
    private val autoHide = Runnable {
        // Not while the user has the keyboard editor or the menu deliberately in use.
        if (videoSeen) setControlsVisible(false)
    }

    private val firstPicture: () -> Unit = {
        runOnUiThread { if (!isFinishing && !isDestroyed) render() }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_mirror)
        paused = savedInstanceState?.getBoolean(KEY_PAUSED) ?: false

        waitingOverlay = findViewById(R.id.waitingOverlay)
        waitingSpinner = findViewById(R.id.waitingSpinner)
        waitingTitle = findViewById(R.id.waitingTitle)
        waitingBody = findViewById(R.id.waitingBody)
        waitingAddress = findViewById(R.id.waitingAddress)
        controlsPanel = findViewById(R.id.controlsPanel)
        controlsHandle = findViewById(R.id.controlsHandle)
        sessionDot = findViewById(R.id.sessionDot)
        sessionStatus = findViewById(R.id.sessionStatus)
        sessionToggle = findViewById(R.id.sessionToggleButton)
        infoBanner = findViewById(R.id.mirrorInfoBanner)
        keyboard = findViewById(R.id.keyboardOverlay)

        bindInput()
        bindSurface()

        controlsHandle.setOnClickListener {
            val show = controlsPanel.visibility != View.VISIBLE
            // The panel and the keyboard editor share the top of the screen.
            if (show) frame.hideEditor()
            setControlsVisible(show)
        }
        findViewById<View>(R.id.actionMenuButton).setOnClickListener {
            startActivity(Intent(this, ActionMenuActivity::class.java))
        }
        findViewById<View>(R.id.disconnectButton).setOnClickListener {
            SessionUi.stop()
            finish()
        }
        resizeButton = findViewById(R.id.keyboardResizeButton)
        frame = KeyboardFrame(findViewById(R.id.mirrorRoot), keyboard, "kbd_overlay", 46) {
            // Keep the editor below the Menu handle, which stays on screen.
            (controlsHandle.parent as View).top + controlsHandle.bottom
        }
        findViewById<View>(R.id.keyboardToggleButton).setOnClickListener {
            val show = keyboard.visibility != View.VISIBLE
            if (!show) {
                keyboard.releaseAll()
                frame.hideEditor()
            }
            keyboard.visibility = if (show) View.VISIBLE else View.GONE
            resizeButton.visibility = keyboard.visibility
            if (show) frame.apply()
        }
        resizeButton.setOnClickListener {
            // Fold the panel away first so the editor does not open on top of it.
            if (!frame.isEditing) setControlsVisible(false)
            frame.toggleEditor()
        }
        findViewById<View>(R.id.rotateButton).setOnClickListener { SessionUi.rotate(this) }
        Backdrop.install(waitingOverlay as android.view.ViewGroup, R.drawable.bg_display)
        sessionToggle.setOnClickListener {
            paused = !paused
            if (paused) {
                keyboard.releaseAll()
                router.reset()
                // Paused means nothing is listening, the microphone included.
                sonarPen.stop()
                SessionUi.stop()
            } else {
                SessionUi.ensureStarted(this)
                sonarPen.start()
            }
            render()
        }

        keyboard.listener = PcKeyboardView.Listener { code, down -> RemoteKeys.send(code, down) }
    }

    private fun bindInput() {
        val root = findViewById<InputSurfaceLayout>(R.id.mirrorRoot)
        root.isFocusableInTouchMode = true
        root.requestFocus()
        // The router applies the Input and Pen settings and only sends while a host is
        // connected, so nothing piles up in the outbox.
        router = PointerRouter(this, SessionUi.prefs(this))
        root.router = router
        sonarPen = SonarPenSession(this, root)
    }

    private fun bindSurface() {
        val surfaceView = findViewById<SurfaceView>(R.id.mirrorSurface)
        val textureView = findViewById<TextureView>(R.id.mirrorTexture)
        surfaceView.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                AppServices.decoderController.setSurface(holder.surface)
                textureView.visibility = View.GONE
            }

            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
                AppServices.decoderController.setSurface(holder.surface)
            }

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                AppServices.decoderController.setSurface(null)
            }
        })

        if (!surfaceView.holder.surface.isValid) {
            textureView.visibility = View.VISIBLE
            textureView.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                override fun onSurfaceTextureAvailable(
                    surface: android.graphics.SurfaceTexture,
                    width: Int,
                    height: Int
                ) {
                    AppServices.decoderController.setSurface(android.view.Surface(surface))
                }

                override fun onSurfaceTextureSizeChanged(
                    surface: android.graphics.SurfaceTexture,
                    width: Int,
                    height: Int
                ) = Unit

                override fun onSurfaceTextureDestroyed(surface: android.graphics.SurfaceTexture): Boolean {
                    AppServices.decoderController.setSurface(null)
                    return true
                }

                override fun onSurfaceTextureUpdated(surface: android.graphics.SurfaceTexture) = Unit
            }
        }
    }

    override fun onStart() {
        super.onStart()
        if (!paused) SessionUi.ensureStarted(this)
        com.supermarsx.uberdisplay.sync.DeviceSync.addAppliedListener(profileApplied)
        // The first picture takes the overlay down at once instead of at the next poll.
        AppServices.decoderController.onFirstPicture = firstPicture
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                while (isActive) {
                    render()
                    delay(500)
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        SessionUi.applyDisplayPrefs(this)
        applyKeyboardPrefs()
        router.reload()
        if (!paused) sonarPen.start()
        renderActionMenu()
        render()
    }

    override fun onPause() {
        super.onPause()
        // The microphone is only held while this screen is in front.
        sonarPen.stop()
    }

    override fun onStop() {
        super.onStop()
        if (AppServices.decoderController.onFirstPicture === firstPicture) {
            AppServices.decoderController.onFirstPicture = null
        }
        keyboard.releaseAll()
        router.reset()
        com.supermarsx.uberdisplay.sync.DeviceSync.removeAppliedListener(profileApplied)
        // A theme change rebuilds this screen; the PC stays connected through it.
        if (!isChangingConfigurations) SessionUi.release(this)
    }

    // A profile pushed by the PC mid-session: take the new input settings at once.
    private val profileApplied: (Set<String>) -> Unit = { changed ->
        applyKeyboardPrefs()
        router.reload()
        if (Backdrop.affectedBy(changed)) Backdrop.refresh(waitingOverlay as android.view.ViewGroup)
    }

    override fun onConfigurationChanged(newConfig: android.content.res.Configuration) {
        super.onConfigurationChanged(newConfig)
        // The keyboard is sized from its container, which rotation changes.
        keyboard.post { frame.apply() }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) SessionUi.applyDisplayPrefs(this)
    }

    private fun applyKeyboardPrefs() {
        val prefs = SessionUi.prefs(this)
        keyboard.applyPrefs(prefs)
        frame.apply()
    }

    private fun setControlsVisible(visible: Boolean) {
        controlsPanel.visibility = if (visible) View.VISIBLE else View.GONE
        controlsHandle.setText(if (visible) R.string.controls_hide else R.string.controls)
        controlsHandle.alpha = if (visible) 0.85f else 0.45f
    }

    /** Draws what is really happening: listening, connected, or showing video. */
    private var fittedFor = 0L

    /** Keeps the picture's proportions: letterboxes instead of stretching to the screen. */
    private fun fitVideo(videoWidth: Int, videoHeight: Int) {
        val root = findViewById<View>(R.id.mirrorRoot)
        val rootWidth = root.width
        val rootHeight = root.height
        if (videoWidth <= 0 || videoHeight <= 0 || rootWidth <= 0 || rootHeight <= 0) return
        val key = (videoWidth.toLong() shl 48) or (videoHeight.toLong() shl 32) or
            (rootWidth.toLong() shl 16) or rootHeight.toLong()
        if (key == fittedFor) return
        fittedFor = key
        val scale = minOf(rootWidth.toFloat() / videoWidth, rootHeight.toFloat() / videoHeight)
        val width = (videoWidth * scale).toInt().coerceAtMost(rootWidth)
        val height = (videoHeight * scale).toInt().coerceAtMost(rootHeight)
        for (id in intArrayOf(R.id.mirrorSurface, R.id.mirrorTexture)) {
            val view = findViewById<View>(id)
            val params = view.layoutParams as android.widget.FrameLayout.LayoutParams
            if (params.width != width || params.height != height) {
                params.width = width
                params.height = height
                params.gravity = android.view.Gravity.CENTER
                view.layoutParams = params
            }
        }
    }

    private fun render() {
        val prefs = SessionUi.prefs(this)
        val link = SessionUi.link()
        val decoder = AppServices.decoderController.getStatus()
        fitVideo(decoder.width, decoder.height)
        val phase = VideoPhase.of(decoder)
        // Only a picture that is really on screen counts, not a socket or a started decoder.
        val streaming = link == SessionUi.Link.LINKED && phase == VideoPhase.PLAYING

        SessionUi.setDot(sessionDot, link)
        sessionStatus.text = when {
            streaming -> SessionUi.withHost(
                this, getString(R.string.link_streaming, decoder.width, decoder.height)
            )
            link == SessionUi.Link.LINKED -> SessionUi.connectedText(this)
            link == SessionUi.Link.WAITING -> getString(R.string.link_waiting)
            else -> getString(R.string.link_off)
        }
        sessionToggle.setText(if (paused) R.string.resume else R.string.pause)

        waitingOverlay.visibility = if (streaming) View.GONE else View.VISIBLE
        if (!streaming) renderWaiting(link, phase, decoder)

        if (streaming && !videoSeen) {
            videoSeen = true
            if (prefs.getBoolean("display_auto_hide", true)) {
                // Optionally leave the menu up for a moment so it can still be reached.
                val delaySec = prefs.getString("display_auto_hide_delay", "0")?.toIntOrNull() ?: 0
                controlsPanel.removeCallbacks(autoHide)
                if (delaySec > 0) controlsPanel.postDelayed(autoHide, delaySec * 1000L) else autoHide.run()
            }
        } else if (!streaming && videoSeen) {
            videoSeen = false
            controlsPanel.removeCallbacks(autoHide)
            setControlsVisible(true)
        }

        if (prefs.getBoolean("display_show_stats", false)) {
            infoBanner.visibility = View.VISIBLE
            val video = videoStats(decoder)
            val network = "tcp ${TransportStatus.tcpState.name.lowercase()} " +
                "in ${TransportStatus.tcpPacketsIn} out ${TransportStatus.tcpPacketsOut} " +
                "queued ${TransportOutbox.tcpQueue.size()}"
            infoBanner.text = when (prefs.getString("display_stats_content", "all")) {
                "video" -> video
                "network" -> network
                else -> getString(R.string.stats_line, video, network)
            }
        } else {
            infoBanner.visibility = View.GONE
        }
    }

    /** The video half of the stats overlay: what the decoder is and what it really does. */
    private fun videoStats(decoder: DecoderStatus): String {
        val parts = mutableListOf("${decoder.mimeType} ${decoder.width}x${decoder.height}")
        if (decoder.decoderStarted) {
            val kind = when (decoder.hardware) {
                true -> "hw"
                false -> "sw"
                null -> "?"
            }
            parts.add("${decoder.decoderName} ($kind)")
        } else {
            parts.add(if (decoder.surfaceBound) "no decoder" else "no surface")
        }
        parts.add(String.format(java.util.Locale.US, "%.0f fps", decoder.fps))
        parts.add(
            "rx ${decoder.framesReceived} dec ${decoder.framesDecoded} shown ${decoder.framesRendered} " +
                "drop ${decoder.framesDropped} skip ${decoder.framesSkipped} kf-req ${decoder.keyframeRequests}"
        )
        if (decoder.awaitingKeyframe) parts.add("waiting for keyframe")
        decoder.lastError?.let { parts.add("last error: $it") }
        return parts.joinToString(" · ")
    }

    private fun renderWaiting(link: SessionUi.Link, phase: VideoPhase, decoder: DecoderStatus) {
        val addresses = SessionUi.addresses(this)
        val usb = SessionUi.isUsbMode(this)
        waitingAddress.visibility = View.GONE
        waitingSpinner.visibility = View.VISIBLE
        when {
            paused || link == SessionUi.Link.OFF -> {
                waitingSpinner.visibility = View.INVISIBLE
                waitingTitle.setText(R.string.paused_title)
                waitingBody.setText(R.string.paused_body)
            }
            link == SessionUi.Link.LINKED -> when (phase) {
                VideoPhase.STARTING, VideoPhase.PLAYING -> {
                    waitingTitle.setText(R.string.video_starting_title)
                    waitingBody.setText(R.string.video_starting_body)
                }
                VideoPhase.STALLED -> {
                    waitingTitle.setText(R.string.video_stalled_title)
                    waitingBody.text = getString(
                        R.string.video_stalled_body,
                        ((decoder.msSinceLastFrame ?: 0L) / 1000).toInt()
                    )
                }
                VideoPhase.DECODER_STUCK -> {
                    waitingTitle.setText(R.string.video_stuck_title)
                    waitingBody.setText(R.string.video_stuck_body)
                }
                VideoPhase.DECODER_FAILED -> {
                    waitingSpinner.visibility = View.INVISIBLE
                    waitingTitle.setText(R.string.video_failed_title)
                    waitingBody.text = getString(
                        R.string.video_failed_body, decoder.mimeType, decoder.width, decoder.height
                    )
                }
                VideoPhase.IDLE -> {
                    waitingTitle.setText(R.string.waiting_video_title)
                    waitingBody.setText(R.string.waiting_video_body)
                }
            }
            usb -> {
                waitingTitle.setText(R.string.waiting_title)
                waitingBody.setText(R.string.waiting_body_usb)
            }
            addresses.isEmpty() -> {
                waitingTitle.setText(R.string.waiting_title)
                waitingBody.setText(R.string.waiting_body_none)
            }
            else -> {
                waitingTitle.setText(R.string.waiting_title)
                waitingBody.text = getString(R.string.waiting_body_wifi, SessionUi.port(this))
                waitingAddress.visibility = View.VISIBLE
                waitingAddress.text = addresses.joinToString("\n")
            }
        }
    }

    private fun renderActionMenu() {
        val container = findViewById<LinearLayout>(R.id.actionMenuContainer)
        container.removeAllViews()
        val items = ActionMenuRepository(this).getItems().take(10)
        findViewById<View>(R.id.actionMenuScroll).visibility =
            if (items.isEmpty()) View.GONE else View.VISIBLE
        for (item in items) {
            val button = MaterialButton(
                this,
                null,
                com.google.android.material.R.attr.materialButtonOutlinedStyle
            )
            button.text = item.title
            button.setOnClickListener { actionMenuSender.sendTap(item) }
            button.setOnLongClickListener {
                actionMenuSender.sendConfig(item)
                Toast.makeText(
                    this,
                    getString(R.string.action_menu_config_sent, item.title),
                    Toast.LENGTH_SHORT
                ).show()
                true
            }
            val params = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            )
            params.marginEnd = (8 * resources.displayMetrics.density).toInt()
            container.addView(button, params)
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        // The SonarPen button can arrive as a headset key; the SDK turns it into its callback.
        if (sonarPen.handleKey(event)) return true
        if (SessionUi.prefs(this).getBoolean("input_hw_keyboard", true) &&
            RemoteKeys.isFromHardwareKeyboard(event) &&
            (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)
        ) {
            // Consume it so Tab, Esc and friends act on the PC instead of this screen.
            if (RemoteKeys.send(event.keyCode, event.action == KeyEvent.ACTION_DOWN)) return true
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putBoolean(KEY_PAUSED, paused)
        super.onSaveInstanceState(outState)
    }

    companion object {
        private const val KEY_PAUSED = "mirror_paused"
    }
}
