package com.supermarsx.uberdisplay.ui

import com.supermarsx.uberdisplay.R

/**
 * The session screens' orientation setting (`display_orientation`) as plain logic: what
 * it is called, whether it is a lock, and whether a lock disagrees with how the device is
 * held. Shared by the Rotate control, the notice on opening a session and Settings.
 */
object OrientationMode {
    const val KEY = "display_orientation"
    const val AUTO = "auto"

    /** In the order of the chooser and of `R.array.orientation_values`. */
    val VALUES = listOf(AUTO, "landscape", "portrait", "landscape_reverse", "portrait_reverse")

    /** Anything unknown follows the device. */
    fun normalize(value: String?): String = if (value in VALUES) value!! else AUTO

    fun isLocked(value: String?): Boolean = normalize(value) != AUTO

    /** True for the landscape locks, false for the portrait ones, null when not locked. */
    fun locksLandscape(value: String?): Boolean? = when (normalize(value)) {
        "landscape", "landscape_reverse" -> true
        "portrait", "portrait_reverse" -> false
        else -> null
    }

    /**
     * True when the screen is locked one way while the device is held the other
     * ([landscapeNow] is how it was held before the lock was applied).
     */
    fun mismatch(value: String?, landscapeNow: Boolean): Boolean {
        val locked = locksLandscape(value) ?: return false
        return locked != landscapeNow
    }

    /** "Orientation: follows the device" / "Locked: portrait". */
    fun statusText(value: String?): Int = when (normalize(value)) {
        "landscape" -> R.string.orientation_locked_landscape
        "portrait" -> R.string.orientation_locked_portrait
        "landscape_reverse" -> R.string.orientation_locked_landscape_reverse
        "portrait_reverse" -> R.string.orientation_locked_portrait_reverse
        else -> R.string.orientation_follows
    }

    /** The short form on the Rotate control itself. */
    fun buttonText(value: String?): Int = when (normalize(value)) {
        "landscape" -> R.string.rotate_locked_landscape
        "portrait" -> R.string.rotate_locked_portrait
        "landscape_reverse" -> R.string.rotate_locked_landscape_reverse
        "portrait_reverse" -> R.string.rotate_locked_portrait_reverse
        else -> R.string.rotate_auto
    }

    /** What the notice on opening a session says for a lock that does not fit. */
    fun mismatchText(value: String?): Int =
        if (locksLandscape(value) == true) R.string.orientation_mismatch_landscape
        else R.string.orientation_mismatch_portrait
}
