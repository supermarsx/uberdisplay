package com.supermarsx.uberdisplay.help

import android.content.Context
import android.graphics.Typeface
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.TextPaint
import android.text.method.LinkMovementMethod
import android.text.style.BackgroundColorSpan
import android.text.style.ClickableSpan
import android.text.style.ForegroundColorSpan
import android.text.style.LeadingMarginSpan
import android.text.style.StyleSpan
import android.text.style.TypefaceSpan
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.widget.TextViewCompat
import com.google.android.material.button.MaterialButton
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.help.HelpModel.Block

/**
 * Draws a help article with ordinary views: no WebView, no HTML. Text comes from the block
 * model, so the only things that can be tapped are the link kinds this class turns into
 * links: other topics, screens of this app and https addresses.
 */
class HelpRenderer(private val context: Context, private val onLink: (String) -> Unit) {
    private val density = context.resources.displayMetrics.density
    private val text = ContextCompat.getColor(context, R.color.ud_text)
    private val muted = ContextCompat.getColor(context, R.color.ud_muted)
    private val gold = ContextCompat.getColor(context, R.color.ud_gold)
    private val link = ContextCompat.getColor(context, R.color.ud_lapis)
    private val raised = ContextCompat.getColor(context, R.color.ud_raised)
    private val border = ContextCompat.getColor(context, R.color.ud_border)
    private val danger = ContextCompat.getColor(context, R.color.ud_danger)

    private fun dp(value: Int): Int = (value * density).toInt()

    /**
     * Fills [container] with [topic] and returns the view of each heading by its anchor, for
     * scrolling. [widthPx] is the room the article has, which decides how tables are laid out.
     */
    fun render(container: LinearLayout, topic: HelpModel.Topic, widthPx: Int): Map<String, View> {
        container.removeAllViews()
        val anchors = HashMap<String, View>()

        container.addView(label(topic.section), margins(top = 16))
        container.addView(
            textView(R.style.TextAppearance_UD_Headline, topic.title).also {
                ViewCompat.setAccessibilityHeading(it, true)
            },
            margins(top = 4)
        )
        container.addView(rule(gold), LinearLayout.LayoutParams(dp(48), dp(1)).apply { topMargin = dp(10) })
        container.addView(
            textView(
                R.style.TextAppearance_UD_Body,
                context.getString(
                    when (topic.platforms) {
                        "android" -> R.string.help_for_device
                        "host" -> R.string.help_for_host
                        else -> R.string.help_for_both
                    }
                )
            ).apply { setTextColor(muted) },
            margins(top = 8)
        )
        related(container, topic)

        val headings = topic.headings.filter { it.level == 2 }
        if (headings.size > 2) contents(container, topic, headings)

        for (block in topic.blocks) {
            when (block) {
                is Block.Heading -> {
                    val view = textView(
                        if (block.level == 2) R.style.TextAppearance_UD_Title else R.style.TextAppearance_UD_Subtitle,
                        spanned(block.spans)
                    )
                    if (block.level == 2) view.textSize = 22f
                    ViewCompat.setAccessibilityHeading(view, true)
                    anchors[block.id] = view
                    container.addView(view, margins(top = if (block.level == 2) 28 else 20))
                }
                is Block.Paragraph -> container.addView(body(spanned(block.spans)), margins(top = 10))
                is Block.Items -> block.items.forEachIndexed { index, item ->
                    val marker = if (block.ordered) "${index + 1}." else "\u2022"
                    container.addView(listItem(marker, spanned(item)), margins(top = if (index == 0) 10 else 6))
                }
                is Block.Table -> container.addView(table(block, widthPx), margins(top = 12))
                is Block.Note -> container.addView(note(block), margins(top = 14))
                is Block.Code -> container.addView(
                    body(block.text).apply {
                        typeface = Typeface.MONOSPACE
                        textSize = 13f
                        setBackgroundColor(raised)
                        setPadding(dp(12), dp(10), dp(12), dp(10))
                        setTextIsSelectable(true)
                    },
                    margins(top = 10)
                )
            }
        }
        return anchors
    }

    /** Buttons for the screens of this app a topic belongs to; host views are named as text. */
    private fun related(container: LinearLayout, topic: HelpModel.Topic) {
        val inflater = LayoutInflater.from(context)
        for (item in topic.links.filter { it.to.startsWith("android:") }) {
            val button = inflater.inflate(R.layout.item_help_action, container, false) as MaterialButton
            button.text = item.label
            button.setOnClickListener { onLink(item.to) }
            container.addView(button)
        }
        val onHost = topic.links.filter { it.to.startsWith("host:") && it.to != "host:/help" }
        if (onHost.isNotEmpty()) {
            container.addView(
                textView(
                    R.style.TextAppearance_UD_Body,
                    context.getString(R.string.help_on_pc, onHost.joinToString(", ") { it.label })
                ).apply { setTextColor(muted) },
                margins(top = 8)
            )
        }
    }

    private fun contents(container: LinearLayout, topic: HelpModel.Topic, headings: List<Block.Heading>) {
        container.addView(label(context.getString(R.string.help_contents)), margins(top = 20))
        for (heading in headings) {
            val title = HelpModel.text(heading.spans)
            val line = SpannableStringBuilder(title)
            line.setSpan(linkSpan("topic:${topic.id}#${heading.id}"), 0, title.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            container.addView(body(line).apply { minHeight = dp(32) }, margins(top = 2))
        }
    }

    private fun margins(top: Int): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
            .apply { topMargin = dp(top) }

    private fun textView(appearance: Int, value: CharSequence): TextView = TextView(context).apply {
        TextViewCompat.setTextAppearance(this, appearance)
        this.text = value
    }

    private fun label(value: String): TextView = textView(R.style.TextAppearance_UD_Label, value)

    private fun body(value: CharSequence): TextView = textView(R.style.TextAppearance_UD_Body, value).apply {
        textSize = 16f
        setLineSpacing(0f, 1.25f)
        setTextColor(this@HelpRenderer.text)
        if (value is Spanned && value.getSpans(0, value.length, ClickableSpan::class.java).isNotEmpty()) {
            movementMethod = LinkMovementMethod.getInstance()
            highlightColor = raised
        }
    }

    private fun rule(color: Int): View = View(context).apply {
        setBackgroundColor(color)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    private fun listItem(marker: String, value: CharSequence): TextView {
        val line = SpannableStringBuilder(marker).append("  ").append(value)
        line.setSpan(LeadingMarginSpan.Standard(dp(8), dp(28)), 0, line.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
        line.setSpan(ForegroundColorSpan(gold), 0, marker.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        return body(line)
    }

    private fun note(block: Block.Note): View {
        val row = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL }
        row.addView(
            rule(if (block.warning) danger else gold),
            LinearLayout.LayoutParams(dp(2), ViewGroup.LayoutParams.MATCH_PARENT)
        )
        val column = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(12), dp(8), dp(4), dp(8))
        }
        column.addView(
            label(context.getString(if (block.warning) R.string.help_warning else R.string.help_note))
                .apply { if (block.warning) setTextColor(danger) }
        )
        column.addView(body(spanned(block.spans)).apply { textSize = 15f }, margins(top = 2))
        row.addView(column, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        return row
    }

    /**
     * A table. With room for its columns it is a grid; otherwise each row is stacked: the
     * first cell as the row's name, then "column: value" lines.
     */
    private fun table(block: Block.Table, widthPx: Int): View {
        val columns = block.head.size
        val widthDp = widthPx / density
        val grid = columns <= 4 && widthDp / columns >= MIN_COLUMN_DP
        val out = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        fun line() = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(1))
        if (grid) {
            out.addView(gridRow(block.head, header = true))
            out.addView(rule(gold), line())
            for (row in block.rows) {
                out.addView(gridRow(row, header = false))
                out.addView(rule(border), line())
            }
        } else {
            out.addView(rule(gold), line())
            for (row in block.rows) {
                val cell = LinearLayout(context).apply {
                    orientation = LinearLayout.VERTICAL
                    setPadding(0, dp(8), 0, dp(8))
                }
                val name = SpannableStringBuilder(spanned(row[0]))
                name.setSpan(StyleSpan(Typeface.BOLD), 0, name.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
                cell.addView(body(name))
                for (i in 1 until row.size) {
                    if (HelpModel.text(row[i]).isBlank()) continue
                    val title = HelpModel.text(block.head.getOrElse(i) { emptyList() })
                    val value = SpannableStringBuilder()
                    if (title.isNotBlank()) {
                        value.append(title).append(": ")
                        value.setSpan(ForegroundColorSpan(muted), 0, value.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    }
                    value.append(spanned(row[i]))
                    cell.addView(body(value).apply { textSize = 15f }, margins(top = 2))
                }
                out.addView(cell)
                out.addView(rule(border), line())
            }
        }
        return out
    }

    private fun gridRow(cells: List<List<HelpModel.Span>>, header: Boolean): View {
        val row = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(8))
        }
        cells.forEachIndexed { index, cell ->
            val view = if (header) label(HelpModel.text(cell)) else body(spanned(cell)).apply { textSize = 15f }
            // The last column usually holds the explanation, so it gets more room.
            val weight = if (index == cells.lastIndex && cells.size > 1) 1.6f else 1f
            row.addView(
                view,
                LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, weight).apply {
                    if (index > 0) marginStart = dp(12)
                }
            )
        }
        return row
    }

    private fun linkSpan(target: String) = object : ClickableSpan() {
        override fun onClick(widget: View) = onLink(target)

        override fun updateDrawState(paint: TextPaint) {
            paint.color = link
            paint.isUnderlineText = true
        }
    }

    /** Spans as styled text. Links to the host's views cannot be followed here and stay text. */
    fun spanned(spans: List<HelpModel.Span>): CharSequence {
        val out = SpannableStringBuilder()
        for (span in spans) {
            val start = out.length
            out.append(span.text)
            val end = out.length
            if (start == end) continue
            if (span.bold) out.setSpan(StyleSpan(Typeface.BOLD), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (span.italic) out.setSpan(StyleSpan(Typeface.ITALIC), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (span.code) {
                out.setSpan(TypefaceSpan("monospace"), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                out.setSpan(BackgroundColorSpan(raised), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            val to = span.to
            if (to != null && canFollow(to)) out.setSpan(linkSpan(to), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        return out
    }

    companion object {
        private const val MIN_COLUMN_DP = 150f

        /** The link kinds that lead somewhere on this device. */
        fun canFollow(target: String): Boolean =
            target.startsWith("topic:") || target.startsWith("android:") || target.startsWith("https://")
    }
}
