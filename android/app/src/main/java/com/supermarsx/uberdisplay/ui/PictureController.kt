package com.supermarsx.uberdisplay.ui

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.app.Activity
import android.content.SharedPreferences
import android.graphics.Color
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.PopupMenu
import android.widget.Toast
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.picture.PictureAnchor
import com.supermarsx.uberdisplay.picture.PictureGeometry
import com.supermarsx.uberdisplay.picture.PictureInput
import com.supermarsx.uberdisplay.picture.PictureMode
import com.supermarsx.uberdisplay.picture.PictureRect
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Places the PC's picture on the Second screen according to the Picture mode settings and
 * keeps the input path ([PictureInput]) on the same rectangle, so a touch always lands on
 * the part of the picture under the finger. The arithmetic is all in [PictureGeometry].
 *
 * The video views are sized and positioned inside [root]; whatever they do not cover is the
 * root's background, which is set to true black here.
 */
class PictureController(
    private val activity: Activity,
    private val root: InputSurfaceLayout,
    private val surfaces: List<View>,
    private val prefs: SharedPreferences,
    private val input: PictureInput,
    private val modeButton: MaterialButton,
    private val zoomButton: MaterialButton,
    private val localZoomButton: MaterialButton,
    private val resetChip: View
) : PictureGestures.Listener {
    /** Takes two-finger gestures for the picture while "Local zoom" is on. */
    val gestures = PictureGestures(root, this)

    private var mode = PictureMode.FIT
    private var anchor = PictureAnchor.CENTER
    private var zoom = 1f
    private var storedZoom = Float.NaN
    private var panX = 0f
    private var panY = 0f
    private var pictureWidth = 0
    private var pictureHeight = 0
    private var streaming = false
    private var localZoom = false
    private var loaded = false

    /** The rectangle the video views have right now; null while they still fill the root. */
    private var shown: PictureRect? = null
    private var animator: ValueAnimator? = null
    private var notice: Toast? = null

    init {
        // The bars beside the picture.
        root.setBackgroundColor(Color.BLACK)
        root.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) {
                // Input follows at once; the views are moved after this layout pass.
                update(animate = false, deferViews = true)
            }
        }
        modeButton.contentDescription = activity.getString(R.string.picture_menu_mode_description)
        modeButton.setOnClickListener { chooseMode() }
        zoomButton.setOnClickListener {
            val next = PictureGeometry.nextStep((zoom * 100).roundToInt())
            setZoom(next / 100f, store = next)
        }
        localZoomButton.setOnClickListener {
            localZoom = !localZoom
            notice?.cancel()
            notice = Toast.makeText(
                activity,
                if (localZoom) R.string.picture_local_zoom_on_notice else R.string.picture_local_zoom_off_notice,
                Toast.LENGTH_SHORT
            ).also { it.show() }
            refreshMenu()
        }
        resetChip.setOnClickListener { setZoom(1f, store = 100) }
        reload()
    }

    /** Reads the Picture mode settings; call when the screen comes to the front. */
    fun reload() {
        val newMode = PictureMode.of(prefs.getString(KEY_MODE, null))
        val newAnchor = PictureAnchor.of(prefs.getString(KEY_ANCHOR, null))
        val newStored = PictureGeometry.zoomOf(prefs.getString(KEY_ZOOM, null))
        val changed = newMode != mode || newAnchor != anchor || newStored != storedZoom
        if (newMode != mode) {
            panX = 0f
            panY = 0f
        }
        // A pinch may have left the zoom between two steps; only a changed setting replaces it.
        if (newStored != storedZoom) zoom = newStored
        mode = newMode
        anchor = newAnchor
        storedZoom = newStored
        update(animate = changed && loaded)
        loaded = true
    }

    /** The size of the picture the decoder shows; 0 while there is none. */
    fun setPicture(width: Int, height: Int) {
        if (width == pictureWidth && height == pictureHeight) return
        pictureWidth = width
        pictureHeight = height
        update(animate = false)
    }

    /** Whether the PC's picture is on screen; the "Reset zoom" chip only shows over it. */
    fun setStreaming(value: Boolean) {
        if (streaming == value) return
        streaming = value
        refreshMenu()
    }

    /** Stops a gesture and an animation in progress; call when the screen stops. */
    fun stop() {
        gestures.reset()
        animator?.end()
    }

    override fun onPictureGesture(focusX: Float, focusY: Float, factor: Float, dx: Float, dy: Float) {
        if (mode != PictureMode.ZOOM) return
        val moved = geometry().zoomedAbout(zoom * factor, focusX, focusY).pannedBy(dx, dy)
        zoom = moved.zoom
        panX = moved.panX
        panY = moved.panY
        update(animate = false)
    }

    private fun geometry() = PictureGeometry(
        pictureWidth, pictureHeight, root.width, root.height, mode, anchor, zoom, panX, panY
    )

    private fun setZoom(value: Float, store: Int) {
        zoom = value
        storedZoom = value
        if (value <= 1f) {
            panX = 0f
            panY = 0f
        }
        prefs.edit().putString(KEY_ZOOM, store.toString()).apply()
        update(animate = true)
    }

    private fun chooseMode() {
        val values = activity.resources.getStringArray(R.array.picture_mode_values)
        val entries = activity.resources.getStringArray(R.array.picture_mode_entries)
        val menu = PopupMenu(activity, modeButton)
        for (i in values.indices) {
            menu.menu.add(0, i, i, entries[i]).apply {
                isCheckable = true
                isChecked = values[i] == mode.value
            }
        }
        menu.setOnMenuItemClickListener { item ->
            prefs.edit().putString(KEY_MODE, values[item.itemId]).apply()
            reload()
            true
        }
        menu.show()
    }

    private fun update(animate: Boolean, deferViews: Boolean = false) {
        val geometry = geometry()
        // Keep what the limits allowed, so a later drag starts from where the picture is.
        if (mode == PictureMode.ZOOM) zoom = geometry.zoom
        panX = geometry.panX
        panY = geometry.panY
        refreshMenu()
        if (!geometry.valid) {
            // No picture or no layout yet: the views stay as they are and the whole
            // surface takes input, as it does on a screen without a picture.
            cancelAnimation()
            input.rect = null
            return
        }
        val target = geometry.rect
        val from = shown
        cancelAnimation()
        if (animate && from != null && from != target && animationsOn()) {
            animator = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = ANIMATION_MS
                addUpdateListener { show(from.lerp(target, it.animatedFraction)) }
                addListener(object : AnimatorListenerAdapter() {
                    override fun onAnimationEnd(animation: Animator) {
                        if (animator === animation) {
                            animator = null
                            show(target)
                        }
                    }
                })
                start()
            }
        } else if (deferViews) {
            input.rect = target
            root.post { if (input.rect == target) show(target) }
        } else {
            show(target)
        }
    }

    private fun cancelAnimation() {
        val running = animator
        // Cleared first, so its end callback does not jump to the old target.
        animator = null
        running?.cancel()
    }

    /** Puts the video views on [rect] and tells the input path, in the same step. */
    private fun show(rect: PictureRect) {
        shown = rect
        input.rect = rect
        for (view in surfaces) {
            val params = view.layoutParams as FrameLayout.LayoutParams
            if (params.width == rect.width && params.height == rect.height &&
                params.leftMargin == rect.left && params.topMargin == rect.top &&
                params.gravity == (Gravity.TOP or Gravity.LEFT)
            ) {
                continue
            }
            params.width = rect.width
            params.height = rect.height
            params.gravity = Gravity.TOP or Gravity.LEFT
            // May be negative: Fill and Zoom reach past the edges, which the root clips.
            params.setMargins(rect.left, rect.top, 0, 0)
            view.layoutParams = params
        }
    }

    private fun refreshMenu() {
        val zooming = mode == PictureMode.ZOOM
        modeButton.text = activity.getString(R.string.picture_menu_mode, activity.getString(label(mode)))
        zoomButton.text = activity.getString(R.string.picture_menu_zoom, (zoom * 100).roundToInt())
        zoomButton.isEnabled = zooming
        localZoomButton.isEnabled = zooming
        val local = zooming && localZoom
        localZoomButton.setText(if (local) R.string.picture_menu_local_zoom_on else R.string.picture_menu_local_zoom_off)
        gestures.enabled = local
        val zoomed = zooming && (zoom > 1.001f || abs(panX) > 0.5f || abs(panY) > 0.5f)
        resetChip.visibility = if (zoomed && streaming) View.VISIBLE else View.GONE
    }

    private fun label(mode: PictureMode): Int = when (mode) {
        PictureMode.FIT -> R.string.picture_mode_fit
        PictureMode.FILL -> R.string.picture_mode_fill
        PictureMode.ZOOM -> R.string.picture_mode_zoom
        PictureMode.STRETCH -> R.string.picture_mode_stretch
    }

    /** False when the system "remove animations" setting is on. */
    private fun animationsOn(): Boolean =
        Settings.Global.getFloat(activity.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) > 0f

    companion object {
        const val KEY_MODE = "display_picture_mode"
        const val KEY_ANCHOR = "display_picture_anchor"
        const val KEY_ZOOM = "display_picture_zoom"
        private const val ANIMATION_MS = 180L
    }
}
