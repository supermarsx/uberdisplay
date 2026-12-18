package com.supermarsx.uberdisplay.help

import android.content.Context
import android.util.AttributeSet
import androidx.preference.Preference
import com.supermarsx.uberdisplay.R

/**
 * A Settings row that opens Help, with no code in the settings screen. The key decides
 * where: `help_open` opens the topic list, `help_topic_<id>` opens that topic (for example
 * `help_topic_usb-overview`). Title and summary default to the general Help texts.
 */
class HelpPreference @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : Preference(context, attrs) {
    init {
        isPersistent = false
        if (title.isNullOrEmpty()) setTitle(R.string.pref_help_title)
        if (summary.isNullOrEmpty() && topic() == null) setSummary(R.string.pref_help_summary)
    }

    private fun topic(): String? = key?.takeIf { it.startsWith(TOPIC_PREFIX) }?.substring(TOPIC_PREFIX.length)

    override fun onClick() {
        HelpActivity.open(context, topic())
    }

    companion object {
        const val TOPIC_PREFIX = "help_topic_"
    }
}
