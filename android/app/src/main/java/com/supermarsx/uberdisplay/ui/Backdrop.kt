package com.supermarsx.uberdisplay.ui

import android.app.Activity
import android.graphics.Color
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import androidx.core.content.ContextCompat
import com.supermarsx.uberdisplay.R

/**
 * Puts a faded Renaissance painting behind a screen. The image resource resolves to a dark
 * work in dark mode and a lighter one in light mode (drawable-night-nodpi vs drawable-nodpi),
 * and a page-coloured scrim on top keeps text readable.
 */
object Backdrop {
    fun install(activity: Activity, image: Int) {
        install(activity.findViewById<ViewGroup>(android.R.id.content), image)
    }

    fun install(container: ViewGroup, image: Int) {
        val context = container.context
        val prefs = SessionUi.prefs(context)
        if (container.findViewWithTag<View>(TAG) != null) return
        // Remembered even when backdrops are off, so [refresh] knows what belongs here.
        container.setTag(R.id.backdrop_image, image)
        if (!prefs.getBoolean("backdrop_enabled", true)) return

        val alpha = when (prefs.getString("backdrop_fade", "balanced")) {
            "subtle" -> 0.93f
            "vivid" -> 0.78f
            else -> 0.87f
        }
        val page = ContextCompat.getColor(context, R.color.ud_ink)
        val scrimColor = Color.argb(
            (alpha * 255).toInt(), Color.red(page), Color.green(page), Color.blue(page)
        )
        val match = ViewGroup.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT
        )
        val scrim = View(context).apply {
            tag = TAG_SCRIM
            setBackgroundColor(scrimColor)
        }
        container.addView(picture(context, image), 0, match)
        container.addView(scrim, 1, ViewGroup.LayoutParams(match))
    }

    /** Applies the backdrop settings again to a screen that is open, after they changed. */
    fun refresh(activity: Activity) {
        refresh(activity.findViewById<ViewGroup>(android.R.id.content))
    }

    fun refresh(container: ViewGroup) {
        val image = (container.findViewWithTag<View>(TAG)?.getTag(R.id.backdrop_image)
            ?: container.getTag(R.id.backdrop_image)) as? Int ?: return
        for (tag in arrayOf(TAG, TAG_SCRIM)) {
            while (true) {
                val view = container.findViewWithTag<View>(tag) ?: break
                view.animate().cancel()
                view.tag = null
                container.removeView(view)
            }
        }
        install(container, image)
    }

    private fun picture(context: android.content.Context, image: Int) = ImageView(context).apply {
        tag = TAG
        setTag(R.id.backdrop_image, image)
        scaleType = ImageView.ScaleType.CENTER_CROP
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        setImageResource(image)
    }

    /** Changes the painting behind [activity], cross-fading when [animate] is set. */
    fun show(activity: Activity, image: Int, animate: Boolean = true) {
        show(activity.findViewById<ViewGroup>(android.R.id.content), image, animate)
    }

    /**
     * Changes the painting of an installed backdrop, or installs one. Like [install] it does
     * nothing when backdrops are turned off, and the strength setting keeps applying because
     * the scrim on top is left alone.
     */
    fun show(container: ViewGroup, image: Int, animate: Boolean = true) {
        val current = container.findViewWithTag<View>(TAG) as? ImageView
        if (current == null) {
            install(container, image)
            return
        }
        if (current.getTag(R.id.backdrop_image) == image) return
        if (!animate) {
            current.animate().cancel()
            current.alpha = 1f
            current.setTag(R.id.backdrop_image, image)
            current.setImageResource(image)
            return
        }
        // The new picture fades in over the old one, just under the scrim.
        val next = picture(container.context, image)
        next.alpha = 0f
        current.tag = null
        container.addView(
            next, container.indexOfChild(current) + 1,
            ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT
            )
        )
        next.animate().alpha(1f).setDuration(FADE_MS).withEndAction {
            container.removeView(current)
        }.start()
    }

    private const val FADE_MS = 320L
    private const val TAG = "backdrop"
    private const val TAG_SCRIM = "backdrop_scrim"
    private val KEYS = setOf("backdrop_enabled", "backdrop_fade")

    /** True when [changed] holds a setting the backdrop is drawn from. */
    fun affectedBy(changed: Set<String>): Boolean = changed.any { it in KEYS }
}
