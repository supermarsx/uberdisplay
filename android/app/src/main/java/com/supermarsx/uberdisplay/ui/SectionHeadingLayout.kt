package com.supermarsx.uberdisplay.ui

import android.content.Context
import android.util.AttributeSet
import android.widget.LinearLayout
import androidx.recyclerview.widget.RecyclerView
import com.supermarsx.uberdisplay.R

/**
 * Root of a settings section heading row (`res/layout/ud_preference_category.xml`).
 *
 * A heading has generous space above it so sections stand apart, except the first row of a
 * list, which sits close to the top of the page. It stays a horizontal LinearLayout so the
 * settings screen can still append its reset button to the row.
 */
class SectionHeadingLayout @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : LinearLayout(context, attrs) {

    private val spaceAbove = resources.getDimensionPixelSize(R.dimen.ud_section_space_above)
    private val spaceAboveFirst = resources.getDimensionPixelSize(R.dimen.ud_section_space_above_first)

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        applySpaceAbove()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        applySpaceAbove()
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    private fun applySpaceAbove() {
        val first = (layoutParams as? RecyclerView.LayoutParams)?.viewLayoutPosition == 0
        val top = if (first) spaceAboveFirst else spaceAbove
        if (paddingTop != top) setPaddingRelative(paddingStart, top, paddingEnd, paddingBottom)
    }
}
