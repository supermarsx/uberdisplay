package com.supermarsx.uberdisplay.ui

import android.content.Context
import android.graphics.Typeface
import androidx.core.content.res.ResourcesCompat
import com.supermarsx.uberdisplay.R

/** The app's two typefaces for text drawn on a canvas or built in code. Loaded once. */
object Fonts {
    private var textFace: Typeface? = null
    private var displayFace: Typeface? = null

    /** Inter, medium weight. */
    fun text(context: Context): Typeface = textFace ?: load(context, R.font.ud_text_medium) {
        Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }.also { textFace = it }

    /** Cormorant Garamond, semibold. */
    fun display(context: Context): Typeface = displayFace ?: load(context, R.font.ud_display) {
        Typeface.SERIF
    }.also { displayFace = it }

    private fun load(context: Context, font: Int, fallback: () -> Typeface): Typeface = try {
        ResourcesCompat.getFont(context.applicationContext, font) ?: fallback()
    } catch (_: RuntimeException) {
        fallback()
    }
}
