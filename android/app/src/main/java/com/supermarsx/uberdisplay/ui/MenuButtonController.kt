package com.supermarsx.uberdisplay.ui

import android.annotation.SuppressLint
import android.content.SharedPreferences
import android.os.Build
import android.os.SystemClock
import android.util.TypedValue
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.RoundedCorner
import android.view.View
import android.view.ViewConfiguration
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Box
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Placement
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Screen
import com.supermarsx.uberdisplay.ui.MenuButtonGeometry.Size
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Makes the small Menu button of a session screen movable and able to fade or hide.
 *
 * [handle] and [panel] must be direct children of [root] laid out at its top-left; this
 * class positions both. The button keeps its own touches (a tap, or a hold and drag), so
 * nothing done to it reaches the PC. The rules themselves live in [MenuButtonGeometry] and
 * [MenuButtonAutoHide].
 *
 * [screen] names the kind of session screen; each kind and each orientation keeps its own
 * position.
 */
class MenuButtonController(
    private val root: View,
    private val handle: MaterialButton,
    private val panel: View,
    private val prefs: SharedPreferences,
    private val screen: String
) {
    private val density = root.resources.displayMetrics.density
    private val touchSlop = ViewConfiguration.get(root.context).scaledTouchSlop
    private val autoHide = MenuButtonAutoHide()
    private var reveal = MenuButtonReveal(300L, 24f * density, SWIPE_MS)

    private var snap = true
    private var idlePercent = 45
    private var threeFingerTap = true
    private var size = ""

    private var dragging = false
    private var settling = false

    private val tick = Runnable { refreshLook(animate = true) }
    private val hold = Runnable { beginDrag() }

    // Press state
    private var pressed = false
    private var revealOnly = false
    private var downRawX = 0f
    private var downRawY = 0f
    private var grabX = 0f
    private var grabY = 0f

    // Reveal-gesture state
    private var watching = false

    init {
        root.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) layout()
        }
        handle.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            // The label changes with the menu, and with it the button's width.
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) layout()
        }
        panel.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> placePanel() }
        // Cutouts and gesture areas arrive (and change with rotation) as window insets.
        ViewCompat.setOnApplyWindowInsetsListener(handle) { _, insets ->
            handle.post { layout() }
            insets
        }
        bindTouch()
        reload()
    }

    /** Reads the settings again; call when the screen comes back to the front. */
    fun reload() {
        val now = SystemClock.uptimeMillis()
        autoHide.configure(
            MenuButtonAutoHide.Mode.of(prefs.getString(KEY_AUTO_HIDE, "fade")),
            prefs.getInt(KEY_DELAY, 3).coerceIn(1, 60) * 1000L,
            now
        )
        idlePercent = prefs.getInt(KEY_OPACITY, 45)
        snap = prefs.getBoolean(KEY_SNAP, true)
        // The three-finger tap is only borrowed while no shortcut is assigned to it.
        threeFingerTap = prefs.getBoolean(KEY_THREE_FINGER, true) &&
            prefs.getString("gesture_three_finger_tap", "").isNullOrBlank()
        reveal = MenuButtonReveal(
            prefs.getInt("gesture_tap_ms", 300).toLong(),
            prefs.getInt("gesture_tap_slop", 24) * density,
            SWIPE_MS
        )
        applySize(prefs.getString(KEY_SIZE, "medium") ?: "medium")
        autoHide.setMenuOpen(panel.visibility == View.VISIBLE, now)
        layout()
        refreshLook(animate = false)
    }

    /** Tells the button whether its menu is open; an open menu keeps it shown. */
    fun onMenuVisible(visible: Boolean) {
        autoHide.setMenuOpen(visible, SystemClock.uptimeMillis())
        refreshLook(animate = true)
        if (visible) placePanel()
    }

    /** Tells the button whether the PC's picture is on screen; it only goes idle over a picture. */
    fun setPicture(showing: Boolean) {
        if (autoHide.picture == showing) return
        autoHide.setPicture(showing, SystemClock.uptimeMillis())
        refreshLook(animate = true)
    }

    /** Brings a faded or hidden button back and restarts the wait. */
    fun wake() {
        autoHide.wake(SystemClock.uptimeMillis())
        refreshLook(animate = true)
    }

    /** True while the button is hidden and a press would only bring it back. */
    val isHidden: Boolean
        get() = autoHide.look == MenuButtonAutoHide.Look.HIDDEN

    /**
     * Pixels at the top of the screen the button occupies, 0 when it is not along the top
     * edge. For things that must stay below it.
     */
    fun topReserve(): Int {
        if (root.height <= 0 || handle.height <= 0) return 0
        return if (handle.y + handle.height / 2f < root.height / 4f) (handle.y + handle.height).roundToInt() else 0
    }

    /**
     * Watches every touch of the session screen for the gestures that bring the button back.
     * It never consumes anything: call it from the activity's dispatchTouchEvent and carry on.
     */
    fun observe(event: MotionEvent) {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                // Only fingers, and only while there is something to bring back.
                watching = event.getToolType(0) == MotionEvent.TOOL_TYPE_FINGER &&
                    autoHide.tick(SystemClock.uptimeMillis()) != MenuButtonAutoHide.Look.SHOWN
                if (watching) reveal.down(event.x, event.y, event.eventTime) else reveal.cancel()
            }
            MotionEvent.ACTION_POINTER_DOWN -> if (watching) reveal.pointerDown(event.pointerCount)
            MotionEvent.ACTION_MOVE -> if (watching) reveal.move(event.x, event.y)
            MotionEvent.ACTION_CANCEL -> {
                watching = false
                reveal.cancel()
            }
            MotionEvent.ACTION_UP -> {
                if (!watching) return
                watching = false
                val stroke = reveal.up(event.x, event.y, event.eventTime) ?: return
                if (threeFingerTap && reveal.isThreeFingerTap(stroke)) {
                    wake()
                } else if (reveal.isQuickSwipe(stroke)) {
                    val area = area() ?: return
                    val offset = IntArray(2).also { root.getLocationInWindow(it) }
                    // The activity sees window coordinates; the geometry works inside root.
                    val swipeIn = MenuButtonGeometry.isSwipeIn(
                        area,
                        MenuButtonGeometry.edges(area, buttonSize(), placement(area)),
                        stroke.startX - offset[0], stroke.startY - offset[1],
                        stroke.endX - offset[0], stroke.endY - offset[1],
                        (EDGE_ZONE_DP * density).roundToInt(),
                        (EDGE_TRAVEL_DP * density).roundToInt()
                    )
                    if (swipeIn) wake()
                }
            }
        }
    }

    // region look

    private fun refreshLook(animate: Boolean) {
        handle.removeCallbacks(tick)
        val now = SystemClock.uptimeMillis()
        autoHide.tick(now)
        val alpha = autoHide.opacity(idlePercent)
        handle.animate().cancel()
        if (settling) {
            // Cancelling cut the move to the drop place short: finish it now.
            settling = false
            handle.animate().setUpdateListener(null)
            layout()
        }
        if (animate && handle.isShown) {
            handle.animate().alpha(alpha).setDuration(FADE_MS).start()
        } else {
            handle.alpha = alpha
        }
        autoHide.deadline()?.let { handle.postDelayed(tick, (it - now).coerceAtLeast(0L)) }
    }

    private fun applySize(value: String) {
        if (value == size) return
        size = value
        val (heightDp, textSp, padDp) = when (value) {
            "small" -> Triple(36, 13f, 12)
            "large" -> Triple(60, 20f, 28)
            else -> Triple(48, 16f, 20)
        }
        val height = (heightDp * density).roundToInt()
        val pad = (padDp * density).roundToInt()
        handle.minHeight = height
        handle.minimumHeight = height
        handle.minWidth = height
        handle.minimumWidth = height
        handle.setTextSize(TypedValue.COMPLEX_UNIT_SP, textSp)
        handle.setPadding(pad, handle.paddingTop, pad, handle.paddingBottom)
    }

    // endregion

    // region position

    private fun landscape(): Boolean = root.width >= root.height

    private fun positionKey(): String = positionKey(screen, landscape())

    private fun buttonSize() = Size(handle.width, handle.height)

    private fun placement(area: Screen): Placement {
        val stored = Placement.decode(prefs.getString(positionKey(), null))
        // With snapping on, a spot stored while it was off moves to its nearest anchor.
        if (snap && stored.anchor == null) {
            val at = MenuButtonGeometry.place(area, buttonSize(), stored)
            return Placement(MenuButtonGeometry.nearestAnchor(area, buttonSize(), at.x, at.y))
        }
        return stored
    }

    /** The screen area in [root]'s own coordinates, with what must be kept clear, or null before layout. */
    private fun area(): Screen? {
        val width = root.width
        val height = root.height
        if (width <= 0 || height <= 0) return null
        var left = 0
        var top = 0
        var right = 0
        var bottom = 0
        var corners = MenuButtonGeometry.Corners()
        val windowInsets = ViewCompat.getRootWindowInsets(root)
        if (windowInsets != null) {
            val insets = windowInsets.getInsets(
                WindowInsetsCompat.Type.systemBars() or
                    WindowInsetsCompat.Type.displayCutout() or
                    WindowInsetsCompat.Type.systemGestures() or
                    WindowInsetsCompat.Type.mandatorySystemGestures() or
                    WindowInsetsCompat.Type.tappableElement()
            )
            // Insets are measured from the window; root may already sit inside some of them.
            val at = IntArray(2).also { root.getLocationInWindow(it) }
            val window = root.rootView
            val gapLeft = at[0]
            val gapTop = at[1]
            val gapRight = (window.width - (at[0] + width)).coerceAtLeast(0)
            val gapBottom = (window.height - (at[1] + height)).coerceAtLeast(0)
            left = (insets.left - gapLeft).coerceAtLeast(0)
            top = (insets.top - gapTop).coerceAtLeast(0)
            right = (insets.right - gapRight).coerceAtLeast(0)
            bottom = (insets.bottom - gapBottom).coerceAtLeast(0)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val platform = windowInsets.toWindowInsets()
                fun radius(position: Int, gapX: Int, gapY: Int): Int {
                    val r = platform?.getRoundedCorner(position)?.radius ?: 0
                    return (r - maxOf(gapX, gapY)).coerceAtLeast(0)
                }
                corners = MenuButtonGeometry.Corners(
                    topLeft = radius(RoundedCorner.POSITION_TOP_LEFT, gapLeft, gapTop),
                    topRight = radius(RoundedCorner.POSITION_TOP_RIGHT, gapRight, gapTop),
                    bottomRight = radius(RoundedCorner.POSITION_BOTTOM_RIGHT, gapRight, gapBottom),
                    bottomLeft = radius(RoundedCorner.POSITION_BOTTOM_LEFT, gapLeft, gapBottom)
                )
            }
        }
        return Screen(
            width, height,
            MenuButtonGeometry.Insets(left, top, right, bottom),
            corners,
            (MARGIN_DP * density).roundToInt()
        )
    }

    /** Puts the button at its stored place for the current orientation, and the menu beside it. */
    private fun layout() {
        if (dragging || settling) return
        val area = area() ?: return
        if (handle.width <= 0 || handle.height <= 0) return
        val at = MenuButtonGeometry.place(area, buttonSize(), placement(area))
        handle.x = at.x.toFloat()
        handle.y = at.y.toFloat()
        placePanel()
    }

    private fun placePanel() {
        if (panel.visibility != View.VISIBLE || panel.width <= 0 || panel.height <= 0) return
        val area = area() ?: return
        val button = Box(handle.x.roundToInt(), handle.y.roundToInt(), handle.width, handle.height)
        val at = MenuButtonGeometry.menuPosition(
            area, button, Size(panel.width, panel.height), (GAP_DP * density).roundToInt()
        )
        if (panel.x != at.x.toFloat()) panel.x = at.x.toFloat()
        if (panel.y != at.y.toFloat()) panel.y = at.y.toFloat()
    }

    // endregion

    // region press and drag

    @SuppressLint("ClickableViewAccessibility")
    private fun bindTouch() {
        // The button handles its whole touch stream itself and always consumes it, so a
        // finger or pen on it (or one that started on it) never reaches the PC.
        handle.setOnTouchListener { _, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    pressed = true
                    revealOnly = autoHide.press(SystemClock.uptimeMillis())
                    refreshLook(animate = true)
                    downRawX = event.rawX
                    downRawY = event.rawY
                    grabX = event.rawX - handle.x
                    grabY = event.rawY - handle.y
                    handle.isPressed = true
                    handle.removeCallbacks(hold)
                    handle.postDelayed(hold, HOLD_MS)
                }
                MotionEvent.ACTION_MOVE -> {
                    if (dragging) {
                        dragTo(event.rawX - grabX, event.rawY - grabY)
                    } else if (pressed && (abs(event.rawX - downRawX) > touchSlop || abs(event.rawY - downRawY) > touchSlop)) {
                        // Moved before the hold was over: neither a tap nor a drag.
                        endPress()
                    }
                }
                MotionEvent.ACTION_UP -> {
                    val wasPressed = pressed
                    val wasDragging = dragging
                    endPress()
                    if (wasDragging) {
                        drop()
                    } else if (wasPressed && !revealOnly) {
                        // The click listener set by the screen opens or closes the menu.
                        handle.performClick()
                    }
                }
                MotionEvent.ACTION_CANCEL -> {
                    val wasDragging = dragging
                    endPress()
                    if (wasDragging) {
                        // Not a deliberate drop: back to where it was.
                        dragging = false
                        autoHide.setDragging(false, SystemClock.uptimeMillis())
                        layout()
                        refreshLook(animate = true)
                    }
                }
            }
            true
        }
    }

    private fun endPress() {
        pressed = false
        handle.removeCallbacks(hold)
        handle.isPressed = false
    }

    private fun beginDrag() {
        if (!pressed) return
        autoHide.setDragging(true, SystemClock.uptimeMillis())
        // Also ends a move to an earlier drop place that is still running.
        refreshLook(animate = false)
        dragging = true
        // The button may just have been put somewhere else under the finger.
        grabX = downRawX - handle.x
        grabY = downRawY - handle.y
        handle.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
        handle.parent?.requestDisallowInterceptTouchEvent(true)
    }

    private fun dragTo(x: Float, y: Float) {
        val area = area() ?: return
        val at = MenuButtonGeometry.clamp(area, buttonSize(), x.roundToInt(), y.roundToInt())
        handle.x = at.x.toFloat()
        handle.y = at.y.toFloat()
        placePanel()
    }

    private fun drop() {
        dragging = false
        autoHide.setDragging(false, SystemClock.uptimeMillis())
        val area = area()
        if (area != null) {
            val placement = MenuButtonGeometry.drop(
                area, buttonSize(), handle.x.roundToInt(), handle.y.roundToInt(), snap
            )
            prefs.edit().putString(positionKey(), placement.encode()).apply()
            val at = MenuButtonGeometry.place(area, buttonSize(), placement)
            settling = true
            handle.animate()
                .x(at.x.toFloat())
                .y(at.y.toFloat())
                .alpha(autoHide.opacity(idlePercent))
                .setDuration(SETTLE_MS)
                .setUpdateListener { placePanel() }
                .withEndAction {
                    settling = false
                    handle.animate().setUpdateListener(null)
                    layout()
                }
                .start()
        }
        // Starts the wait again without cutting the settle animation short.
        handle.removeCallbacks(tick)
        autoHide.deadline()?.let {
            handle.postDelayed(tick, (it - SystemClock.uptimeMillis()).coerceAtLeast(0L))
        }
    }

    // endregion

    companion object {
        const val KEY_AUTO_HIDE = "menu_button_auto_hide"
        const val KEY_DELAY = "menu_button_hide_delay"
        const val KEY_OPACITY = "menu_button_idle_opacity"
        const val KEY_SIZE = "menu_button_size"
        const val KEY_SNAP = "menu_button_snap"
        const val KEY_THREE_FINGER = "menu_button_three_finger"
        private const val POSITION_PREFIX = "menu_button_pos_"

        /** The session screen kinds that have a Menu button. */
        const val SCREEN_MIRROR = "mirror"

        private const val HOLD_MS = 300L
        private const val FADE_MS = 200L
        private const val SETTLE_MS = 160L
        private const val SWIPE_MS = 600L
        private const val MARGIN_DP = 10
        private const val GAP_DP = 6
        private const val EDGE_ZONE_DP = 24
        private const val EDGE_TRAVEL_DP = 48

        /** The settings key holding the position for one screen kind and orientation. */
        fun positionKey(screen: String, landscape: Boolean): String =
            POSITION_PREFIX + screen + if (landscape) "_land" else "_port"

        /** Forgets every stored position, so the button returns to the top centre. */
        fun resetPositions(prefs: SharedPreferences) {
            val editor = prefs.edit()
            for (key in prefs.all.keys) if (key.startsWith(POSITION_PREFIX)) editor.remove(key)
            editor.apply()
        }
    }
}
