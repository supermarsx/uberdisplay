package com.supermarsx.uberdisplay.help

import android.content.Context
import android.util.AttributeSet
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.R

/**
 * A button that opens Help. Put it in a layout and it needs no code in the screen:
 * `android:tag` may name the topic to open, with an optional heading (`second-screen#menu`).
 * Without text of its own it says "Help".
 */
class HelpButton @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = com.google.android.material.R.attr.materialButtonStyle
) : MaterialButton(context, attrs, defStyleAttr) {
    init {
        if (text.isNullOrEmpty()) setText(R.string.help_title)
        setOnClickListener {
            val target = (tag as? String).orEmpty()
            HelpActivity.open(
                context,
                target.substringBefore('#').ifEmpty { null },
                target.substringAfter('#', "").ifEmpty { null }
            )
        }
    }
}
