package com.supermarsx.uberdisplay.screentest

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.hardware.display.DisplayManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.TypedValue
import android.view.Display
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.core.widget.TextViewCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.media.DeviceDisplay
import com.supermarsx.uberdisplay.ui.PenTestActivity
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Tests this device's own screen and touch panel with no PC: full-screen pictures for the
 * display, a moving bar that measures the refresh rate actually delivered, touch tests, and
 * a local video decode test. A tap steps to the next picture (in the touch tests the Menu
 * button does); Back leaves. What was measured is kept by [ScreenTestResults] for the
 * diagnostics report.
 */
class ScreenTestActivity : AppCompatActivity() {
    private lateinit var picture: ScreenTestView
    private lateinit var video: SurfaceView
    private lateinit var overlay: View
    private lateinit var info: View
    private lateinit var readout: TextView
    private lateinit var nameView: TextView
    private lateinit var hintView: TextView
    private lateinit var menuButton: View
    private lateinit var panel: View
    private lateinit var panelList: LinearLayout

    private val main = Handler(Looper.getMainLooper())
    private val decode = LocalDecodeTest()

    private var hdr = false
    private var patterns = ScreenTestPattern.available(hdr = false, decoder = true)
    private var current = ScreenTestPattern.BLACK

    /** The display mode asked for, 0 for whatever the system picks. */
    private var modeChoice = 0
    private var corner = 0
    private var controlsShown = true
    private var swallowTap = false
    private var resumed = false

    private var fingersDown = false
    private val hideControls = Runnable { if (!fingersDown) setControlsShown(false) }

    private val tick = object : Runnable {
        override fun run() {
            updateReadout()
            main.postDelayed(this, READOUT_MS)
        }
    }

    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) = Unit

        override fun onDisplayRemoved(displayId: Int) = Unit

        override fun onDisplayChanged(displayId: Int) {
            if (displayId == Display.DEFAULT_DISPLAY) syncRefreshRate()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            // The pictures must reach the pixels beside a cutout as well.
            window.attributes = window.attributes.also {
                it.layoutInDisplayCutoutMode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                } else {
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                }
            }
        }
        WindowCompat.setDecorFitsSystemWindows(window, false)
        setContentView(R.layout.activity_screen_test)

        picture = findViewById(R.id.screenTestView)
        video = findViewById(R.id.screenTestVideo)
        overlay = findViewById(R.id.screenTestOverlay)
        info = findViewById(R.id.screenTestInfo)
        readout = findViewById(R.id.screenTestReadout)
        nameView = findViewById(R.id.screenTestName)
        hintView = findViewById(R.id.screenTestHint)
        menuButton = findViewById(R.id.screenTestMenuButton)
        panel = findViewById(R.id.screenTestPanel)
        panelList = findViewById(R.id.screenTestPanelList)

        hideBars()
        ViewCompat.setOnApplyWindowInsetsListener(findViewById(R.id.screenTestRoot)) { _, insets ->
            applyInsets(insets)
            insets
        }

        picture.onTouched = { event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    fingersDown = true
                    // A tap on a picture whose controls are hidden only brings them back.
                    swallowTap = !controlsShown
                    wakeControls()
                }
                // The wait before the labels hide starts again when the last finger lifts.
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    fingersDown = false
                    wakeControls()
                }
                // While a finger stays down the labels stay.
                else -> if (!controlsShown) wakeControls()
            }
        }
        picture.onTap = {
            when {
                panel.visibility == View.VISIBLE -> setPanelOpen(false)
                swallowTap -> swallowTap = false
                else -> step(1)
            }
        }
        menuButton.setOnClickListener { setPanelOpen(panel.visibility != View.VISIBLE) }

        video.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                if (current == ScreenTestPattern.DECODER) decode.start(holder.surface)
            }

            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                // Returns only once the decoder has let go of the surface.
                decode.stop()
            }
        })

        // Settings open the tester on one page: "Test gestures" on the gesture page.
        intent.getStringExtra(EXTRA_PATTERN)?.let { name ->
            ScreenTestPattern.values().firstOrNull { it.name == name }?.let { current = it }
        }
        savedInstanceState?.let { state ->
            corner = state.getInt(KEY_CORNER, 0)
            current = ScreenTestPattern.values().getOrNull(state.getInt(KEY_PATTERN, 0)) ?: current
            if (current !in patterns) current = patterns.first()
        }
        picture.pacing.reset(currentRefreshRate().toDouble())
        placeControls()
        show(current)
        probeHdr()
    }

    /** Whether the display reports an HDR format; the probe can be slow the first time. */
    private fun probeHdr() {
        val app = applicationContext
        Thread({
            val reported = try {
                DeviceDisplay.probe(app).hdrMask != 0
            } catch (_: RuntimeException) {
                false
            }
            main.post {
                // Brighter-than-white colours can only be drawn from Android 10.
                hdr = reported && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
                if (isFinishing || isDestroyed || !hdr) return@post
                patterns = ScreenTestPattern.available(hdr = true, decoder = true)
                show(current)
            }
        }, "screen-test-probe").start()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putInt(KEY_PATTERN, current.ordinal)
        outState.putInt(KEY_CORNER, corner)
        super.onSaveInstanceState(outState)
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        hideBars()
        (getSystemService(Context.DISPLAY_SERVICE) as? DisplayManager)?.registerDisplayListener(displayListener, main)
        syncRefreshRate()
        picture.start()
        main.removeCallbacks(tick)
        tick.run()
        wakeControls()
    }

    override fun onPause() {
        resumed = false
        main.removeCallbacks(tick)
        main.removeCallbacks(hideControls)
        picture.stop()
        (getSystemService(Context.DISPLAY_SERVICE) as? DisplayManager)?.unregisterDisplayListener(displayListener)
        super.onPause()
    }

    override fun onDestroy() {
        main.removeCallbacksAndMessages(null)
        decode.stop()
        super.onDestroy()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        // A system gesture or a dialog can bring the bars back.
        if (hasFocus) hideBars()
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        when (keyCode) {
            KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_SPACE, KeyEvent.KEYCODE_PAGE_DOWN -> step(1)
            KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_PAGE_UP -> step(-1)
            KeyEvent.KEYCODE_MENU, KeyEvent.KEYCODE_M -> setPanelOpen(panel.visibility != View.VISIBLE)
            else -> return super.onKeyDown(keyCode, event)
        }
        return true
    }

    // region window

    private fun hideBars() {
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(WindowInsetsCompat.Type.systemBars())
    }

    private fun applyInsets(insets: WindowInsetsCompat) {
        // Where bars and cutouts are, whether or not the bars are showing right now.
        val bars = insets.getInsetsIgnoringVisibility(WindowInsetsCompat.Type.systemBars())
        val cutout = insets.getInsets(WindowInsetsCompat.Type.displayCutout())
        picture.safeInsets = PatternGeometry.Insets(
            maxOf(bars.left, cutout.left), maxOf(bars.top, cutout.top),
            maxOf(bars.right, cutout.right), maxOf(bars.bottom, cutout.bottom)
        )
        val gestures = insets.getInsetsIgnoringVisibility(WindowInsetsCompat.Type.systemGestures())
        picture.gestureInsets = PatternGeometry.Insets(gestures.left, gestures.top, gestures.right, gestures.bottom)
        picture.cutouts = insets.displayCutout?.boundingRects.orEmpty()
        // The controls keep clear of cutouts and of bars that are showing.
        val visible = insets.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
        )
        val pad = dp(12)
        overlay.setPadding(pad + visible.left, pad + visible.top, pad + visible.right, pad + visible.bottom)
    }

    private fun currentDisplay(): Display? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        try {
            display
        } catch (_: UnsupportedOperationException) {
            null
        }
    } else {
        @Suppress("DEPRECATION")
        windowManager.defaultDisplay
    }

    private fun currentRefreshRate(): Float = currentDisplay()?.refreshRate ?: 0f

    /** The display's modes at the size it runs in now, slowest first; empty before Android 6. */
    private fun refreshChoices(): List<RefreshChoices.Mode> {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return emptyList()
        val display = currentDisplay() ?: return emptyList()
        val now = display.mode
        return RefreshChoices.atSize(
            RefreshChoices.Mode(now.modeId, now.physicalWidth, now.physicalHeight, now.refreshRate),
            display.supportedModes.map {
                RefreshChoices.Mode(it.modeId, it.physicalWidth, it.physicalHeight, it.refreshRate)
            }
        )
    }

    private fun setMode(modeId: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return
        modeChoice = modeId
        window.attributes = window.attributes.also { it.preferredDisplayModeId = modeId }
        // The change is reported through the display listener; this covers a display that
        // was already in the mode asked for.
        main.postDelayed({ syncRefreshRate() }, 500)
        if (panel.visibility == View.VISIBLE) buildPanel()
    }

    /** Starts the frame measurement over when the display's refresh rate has changed. */
    private fun syncRefreshRate() {
        val rate = currentRefreshRate().toDouble()
        if (abs(rate - picture.pacing.nominalHz) > 0.01) {
            picture.restartMotion(rate)
            if (panel.visibility == View.VISIBLE) buildPanel()
        }
    }

    // endregion

    // region patterns

    private fun step(delta: Int) = show(ScreenTestPattern.step(patterns, current, delta))

    private fun show(pattern: ScreenTestPattern) {
        current = pattern
        picture.pattern = pattern
        ScreenTestResults.viewed(pattern, patterns.size)
        nameView.text = getString(
            R.string.screen_test_position, getString(nameOf(pattern)), patterns.indexOf(pattern) + 1, patterns.size
        )
        hintView.setText(hintOf(pattern))
        readout.visibility = if (pattern.group == ScreenTestGroup.DISPLAY) View.GONE else View.VISIBLE
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            // Only the HDR patches ask the system for an HDR picture.
            val wanted = if (pattern == ScreenTestPattern.HDR) {
                ActivityInfo.COLOR_MODE_HDR
            } else {
                ActivityInfo.COLOR_MODE_DEFAULT
            }
            if (window.colorMode != wanted) window.colorMode = wanted
        }
        if (pattern == ScreenTestPattern.DECODER) {
            sizeVideo()
            video.visibility = View.VISIBLE
        } else {
            // Hiding the view destroys its surface, which stops the decoder.
            video.visibility = View.GONE
        }
        updateReadout()
        wakeControls()
        if (panel.visibility == View.VISIBLE) buildPanel()
    }

    /** The clip's shape, as large as fits in about two thirds of the screen. */
    private fun sizeVideo() {
        val root = findViewById<View>(R.id.screenTestRoot)
        val availableWidth = (if (root.width > 0) root.width else resources.displayMetrics.widthPixels) * 2 / 3
        val availableHeight = (if (root.height > 0) root.height else resources.displayMetrics.heightPixels) * 2 / 3
        val scale = min(
            availableWidth.toFloat() / TestClipPicture.WIDTH, availableHeight.toFloat() / TestClipPicture.HEIGHT
        )
        video.layoutParams = (video.layoutParams as FrameLayout.LayoutParams).also {
            it.width = (TestClipPicture.WIDTH * scale).roundToInt()
            it.height = (TestClipPicture.HEIGHT * scale).roundToInt()
        }
    }

    private fun nameOf(pattern: ScreenTestPattern): Int = when (pattern) {
        ScreenTestPattern.BLACK -> R.string.screen_test_name_black
        ScreenTestPattern.WHITE -> R.string.screen_test_name_white
        ScreenTestPattern.RED -> R.string.screen_test_name_red
        ScreenTestPattern.GREEN -> R.string.screen_test_name_green
        ScreenTestPattern.BLUE -> R.string.screen_test_name_blue
        ScreenTestPattern.GREY_25 -> R.string.screen_test_name_grey_25
        ScreenTestPattern.GREY_50 -> R.string.screen_test_name_grey_50
        ScreenTestPattern.GREY_75 -> R.string.screen_test_name_grey_75
        ScreenTestPattern.GRADIENT -> R.string.screen_test_name_gradient
        ScreenTestPattern.BANDING -> R.string.screen_test_name_banding
        ScreenTestPattern.PIXEL_GRID -> R.string.screen_test_name_pixel_grid
        ScreenTestPattern.CHECKERBOARD -> R.string.screen_test_name_checkerboard
        ScreenTestPattern.SHARPNESS -> R.string.screen_test_name_sharpness
        ScreenTestPattern.GEOMETRY -> R.string.screen_test_name_geometry
        ScreenTestPattern.DEAD_PIXEL_SWEEP -> R.string.screen_test_name_sweep
        ScreenTestPattern.UNIFORMITY -> R.string.screen_test_name_uniformity
        ScreenTestPattern.CONTRAST -> R.string.screen_test_name_contrast
        ScreenTestPattern.HDR -> R.string.screen_test_name_hdr
        ScreenTestPattern.MOTION -> R.string.screen_test_name_motion
        ScreenTestPattern.TOUCH_POINTS -> R.string.screen_test_name_touch_points
        ScreenTestPattern.TOUCH_TRACE -> R.string.screen_test_name_touch_trace
        ScreenTestPattern.TOUCH_EDGES -> R.string.screen_test_name_touch_edges
        ScreenTestPattern.TOUCH_GESTURES -> R.string.screen_test_name_touch_gestures
        ScreenTestPattern.DECODER -> R.string.screen_test_name_decoder
        ScreenTestPattern.RESULTS -> R.string.screen_test_name_results
    }

    private fun hintOf(pattern: ScreenTestPattern): Int = when (pattern) {
        ScreenTestPattern.BLACK -> R.string.screen_test_hint_black
        ScreenTestPattern.WHITE -> R.string.screen_test_hint_white
        ScreenTestPattern.RED, ScreenTestPattern.GREEN, ScreenTestPattern.BLUE -> R.string.screen_test_hint_colour
        ScreenTestPattern.GREY_25, ScreenTestPattern.GREY_50, ScreenTestPattern.GREY_75 -> R.string.screen_test_hint_grey
        ScreenTestPattern.GRADIENT -> R.string.screen_test_hint_gradient
        ScreenTestPattern.BANDING -> R.string.screen_test_hint_banding
        ScreenTestPattern.PIXEL_GRID -> R.string.screen_test_hint_pixel_grid
        ScreenTestPattern.CHECKERBOARD -> R.string.screen_test_hint_checkerboard
        ScreenTestPattern.SHARPNESS -> R.string.screen_test_hint_sharpness
        ScreenTestPattern.GEOMETRY -> R.string.screen_test_hint_geometry
        ScreenTestPattern.DEAD_PIXEL_SWEEP -> R.string.screen_test_hint_sweep
        ScreenTestPattern.UNIFORMITY -> R.string.screen_test_hint_uniformity
        ScreenTestPattern.CONTRAST -> R.string.screen_test_hint_contrast
        ScreenTestPattern.HDR -> R.string.screen_test_hint_hdr
        ScreenTestPattern.MOTION -> R.string.screen_test_hint_motion
        ScreenTestPattern.TOUCH_POINTS -> R.string.screen_test_hint_touch_points
        ScreenTestPattern.TOUCH_TRACE -> R.string.screen_test_hint_touch_trace
        ScreenTestPattern.TOUCH_EDGES -> R.string.screen_test_hint_touch_edges
        ScreenTestPattern.TOUCH_GESTURES -> R.string.screen_test_hint_touch_gestures
        ScreenTestPattern.DECODER -> R.string.screen_test_hint_decoder
        ScreenTestPattern.RESULTS -> R.string.screen_test_hint_results
    }

    private fun groupName(group: ScreenTestGroup): Int = when (group) {
        ScreenTestGroup.DISPLAY -> R.string.screen_test_group_display
        ScreenTestGroup.MOTION -> R.string.screen_test_group_motion
        ScreenTestGroup.TOUCH -> R.string.screen_test_group_touch
        ScreenTestGroup.DECODER -> R.string.screen_test_group_decoder
        ScreenTestGroup.RESULTS -> R.string.screen_test_group_results
    }

    // endregion

    // region readout

    private fun updateReadout() {
        val text: CharSequence = when (current.group) {
            ScreenTestGroup.DISPLAY -> return
            ScreenTestGroup.MOTION -> motionReadout()
            ScreenTestGroup.TOUCH -> touchReadout()
            ScreenTestGroup.DECODER -> decoderReadout()
            ScreenTestGroup.RESULTS -> ScreenTestResults.summary()
                ?.let { ScreenTestResults.lines(it).joinToString("\n") }.orEmpty()
        }
        // Unchanged text is left alone: setting it would lay the block out again.
        if (readout.text.toString() != text.toString()) readout.text = text
    }

    private fun motionReadout(): String {
        val pacing = picture.pacing
        val delivered = pacing.meanHz()
        val p99 = pacing.percentileMs(99.0)
        if (resumed && pacing.frames >= MIN_FRAMES && pacing.nominalHz > 0) {
            ScreenTestResults.motion(
                RefreshResult(
                    nominalHz = pacing.nominalHz.toFloat(),
                    deliveredHz = delivered.toFloat(),
                    frames = pacing.frames,
                    dropped = pacing.dropped,
                    p99Ms = p99.toFloat()
                )
            )
        }
        return getString(
            R.string.screen_test_motion_readout,
            DeviceDisplay.formatHz(pacing.nominalHz.toFloat()),
            delivered,
            pacing.frames,
            pacing.dropped,
            p99,
            pacing.worstNs / 1e6
        )
    }

    private fun touchReadout(): String {
        // The gesture page names what was recognised instead of counting samples.
        if (current == ScreenTestPattern.TOUCH_GESTURES) return picture.gestures.lines().joinToString("\n")
        val touch = picture.touch
        if (touch.maxContacts > 0) ScreenTestResults.touch(touch.maxContacts, touch.peakHz.toFloat())
        val lines = ArrayList<String>()
        lines += getString(R.string.screen_test_touch_contacts, touch.contacts, touch.maxContacts)
        lines += if (touch.sampleHz > 0) {
            getString(R.string.screen_test_touch_rate, touch.sampleHz.roundToInt(), touch.peakHz.roundToInt())
        } else {
            getString(R.string.screen_test_touch_rate_none)
        }
        if (current == ScreenTestPattern.TOUCH_TRACE) {
            picture.trace?.let { grid ->
                if (grid.touched > 0) ScreenTestResults.trace(grid.fraction)
                lines += getString(R.string.screen_test_trace_cells, grid.touched, grid.total)
            }
        }
        return lines.joinToString("\n")
    }

    private fun decoderReadout(): String {
        decode.failure?.let { problem ->
            val line = getString(R.string.screen_test_decoder_failed, problem)
            ScreenTestResults.decoder("the test clip could not be made ($problem)")
            return line
        }
        if (!decode.playing) return getString(R.string.screen_test_decoder_preparing)
        val status = decode.status()
        val decoderName = status.decoderName.ifEmpty { getString(R.string.screen_test_decoder_none) }
        val kind = getString(
            when (status.hardware) {
                true -> R.string.screen_test_decoder_hardware
                false -> R.string.screen_test_decoder_software
                null -> R.string.screen_test_decoder_unknown
            }
        )
        val problem = status.lastError
        ScreenTestResults.decoder(
            "H.264 ${TestClipPicture.WIDTH}x${TestClipPicture.HEIGHT} through " +
                (if (status.decoderName.isEmpty()) "no decoder" else "${status.decoderName} ($kind)") +
                ", ${status.framesRendered} frames shown" +
                (problem?.let { ", last error: $it" } ?: ", no error")
        )
        val lines = ArrayList<String>()
        lines += getString(R.string.screen_test_decoder_clip, TestClipPicture.WIDTH, TestClipPicture.HEIGHT, decode.encoderName)
        lines += getString(R.string.screen_test_decoder_name, decoderName, kind)
        lines += getString(
            R.string.screen_test_decoder_frames,
            status.framesReceived, status.framesDecoded, status.framesRendered, status.framesDropped, status.fps
        )
        lines += if (problem != null) {
            getString(R.string.screen_test_decoder_error, problem)
        } else {
            getString(R.string.screen_test_decoder_no_error)
        }
        return lines.joinToString("\n")
    }

    // endregion

    // region controls

    /** Shows the controls and, over a display picture, starts the wait before they hide. */
    private fun wakeControls() {
        main.removeCallbacks(hideControls)
        setControlsShown(true)
        // Every test hides its labels after a while without a touch, so the whole screen can be checked.
        val hides = panel.visibility != View.VISIBLE
        if (hides && resumed) main.postDelayed(hideControls, HIDE_MS)
    }

    private fun setControlsShown(shown: Boolean) {
        if (controlsShown == shown) return
        controlsShown = shown
        picture.showLabels = shown
        readout.animate().cancel()
        readout.animate().alpha(if (shown) 1f else 0f).setDuration(if (shown) 120 else 200).start()
        for (view in listOf(info, menuButton)) {
            view.animate().cancel()
            if (shown) {
                view.visibility = View.VISIBLE
                view.animate().alpha(1f).setDuration(120).start()
            } else {
                // Gone from the picture entirely: nothing may cover a pixel being checked.
                view.animate().alpha(0f).setDuration(200).withEndAction { view.visibility = View.INVISIBLE }.start()
            }
        }
    }

    private fun setPanelOpen(open: Boolean) {
        if (open) buildPanel()
        panel.visibility = if (open) View.VISIBLE else View.GONE
        wakeControls()
    }

    /** Puts the Menu button in one of the four corners and the text block out of its way. */
    private fun placeControls() {
        val top = corner == 0 || corner == 3
        val end = corner == 0 || corner == 1
        val buttonGravity = (if (top) Gravity.TOP else Gravity.BOTTOM) or (if (end) Gravity.END else Gravity.START)
        (menuButton.layoutParams as FrameLayout.LayoutParams).gravity = buttonGravity
        (panel.layoutParams as FrameLayout.LayoutParams).gravity = buttonGravity
        (info.layoutParams as FrameLayout.LayoutParams).gravity =
            (if (top) Gravity.BOTTOM else Gravity.TOP) or Gravity.START
        menuButton.requestLayout()
        panel.requestLayout()
        info.requestLayout()
    }

    private fun buildPanel() {
        panelList.removeAllViews()
        header(R.string.screen_test_title)
        row(getString(R.string.screen_test_next)) { step(1) }
        row(getString(R.string.screen_test_previous)) { step(-1) }
        if (current == ScreenTestPattern.MOTION) {
            val choices = refreshChoices()
            if (choices.isNotEmpty()) {
                header(R.string.screen_test_refresh_header)
                row(getString(R.string.screen_test_refresh_auto), selected = modeChoice == 0) { setMode(0) }
                for (choice in choices) {
                    val label = getString(R.string.screen_test_refresh_mode, DeviceDisplay.formatHz(choice.refresh))
                    row(label, selected = modeChoice == choice.id) { setMode(choice.id) }
                }
            }
            row(getString(R.string.screen_test_restart_count)) {
                picture.restartMotion(currentRefreshRate().toDouble())
            }
        }
        if (current.group == ScreenTestGroup.TOUCH) {
            row(getString(R.string.screen_test_clear_touch)) { picture.clearTouch() }
        }
        header(R.string.screen_test_more_header)
        row(getString(R.string.screen_test_open_pen)) {
            startActivity(Intent(this, PenTestActivity::class.java))
        }
        row(getString(R.string.screen_test_move_button)) {
            corner = (corner + 1) % 4
            placeControls()
        }
        row(getString(R.string.screen_test_clear_results)) {
            ScreenTestResults.clear()
            ScreenTestResults.viewed(current, patterns.size)
            updateReadout()
        }
        row(getString(R.string.screen_test_close)) { finish() }
        for (group in ScreenTestGroup.values()) {
            val members = patterns.filter { it.group == group }
            if (members.isEmpty()) continue
            header(groupName(group))
            for (pattern in members) {
                row(getString(nameOf(pattern)), selected = pattern == current) {
                    setPanelOpen(false)
                    show(pattern)
                }
            }
        }
    }

    private fun header(title: Int) {
        panelList.addView(
            TextView(this).apply {
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
                setText(title)
                setPadding(dp(16), dp(16), dp(16), dp(4))
            },
            ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
        )
    }

    private fun row(label: CharSequence, selected: Boolean = false, action: () -> Unit) {
        val touchFeedback = TypedValue().also {
            theme.resolveAttribute(android.R.attr.selectableItemBackground, it, true)
        }
        panelList.addView(
            TextView(this).apply {
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Subtitle)
                text = label
                gravity = Gravity.CENTER_VERTICAL
                minHeight = dp(48)
                setPadding(dp(16), 0, dp(16), 0)
                isSelected = selected
                if (selected) setTextColor(ContextCompat.getColor(context, R.color.ud_gold))
                setBackgroundResource(touchFeedback.resourceId)
                isClickable = true
                isFocusable = true
                setOnClickListener { action() }
            },
            ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
        )
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).roundToInt()

    // endregion

    companion object {
        /** Optional: the name of the [ScreenTestPattern] to open on. */
        const val EXTRA_PATTERN = "pattern"

        private const val KEY_PATTERN = "pattern"
        private const val KEY_CORNER = "corner"
        private const val READOUT_MS = 250L
        private const val HIDE_MS = 5_000L

        /** A measurement shorter than this says too little to be kept. */
        private const val MIN_FRAMES = 60L
    }
}
