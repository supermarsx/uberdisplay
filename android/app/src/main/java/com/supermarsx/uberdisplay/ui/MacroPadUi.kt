package com.supermarsx.uberdisplay.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.GridLayout
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.RadioGroup
import android.widget.ScrollView
import android.widget.TextView
import androidx.appcompat.app.AlertDialog
import androidx.core.content.ContextCompat
import androidx.core.widget.TextViewCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.checkbox.MaterialCheckBox
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroButton
import com.supermarsx.uberdisplay.input.MacroHistory
import com.supermarsx.uberdisplay.input.MacroIcons
import com.supermarsx.uberdisplay.input.MacroKind
import com.supermarsx.uberdisplay.input.MacroLocal
import com.supermarsx.uberdisplay.input.MacroPadFormat
import com.supermarsx.uberdisplay.input.MacroPadView
import com.supermarsx.uberdisplay.input.MacroResult
import com.supermarsx.uberdisplay.transport.HostRegistry

/** The dialogs of the macro pad, shared by the Macro pad screen and the panel over the Second screen. */
object MacroPadUi {
    /**
     * Who the buttons defined on a PC belong to: the connected PC by name, else the PC that
     * connected last, else "the PC".
     */
    fun managedBy(context: Context): String {
        HostText.connectedRecord(context)?.let(HostRegistry::displayName)?.let { return it }
        val last = HostRegistry.load(SessionUi.prefs(context))
            .filter { HostRegistry.displayName(it) != null }
            .maxByOrNull { it.lastConnectedMs }
        return last?.let(HostRegistry::displayName) ?: context.getString(R.string.macro_the_pc)
    }

    /** The colour a tile colour name stands for. */
    fun colorFor(context: Context, name: String): Int = ContextCompat.getColor(
        context,
        when (MacroPadFormat.colorOf(name)) {
            "accent" -> R.color.ud_lapis
            "ok" -> R.color.ud_ok
            "gold" -> R.color.ud_gold
            "danger" -> R.color.ud_danger
            "muted" -> R.color.ud_muted
            "ink" -> R.color.ud_primary
            "raised" -> R.color.ud_raised_high
            else -> R.color.ud_raised
        }
    )

    /** The last presses of the pad: when, which tile, how it went and what the PC said. */
    fun showHistory(context: Context, pad: MacroPadView) {
        val entries = MacroHistory.shared.list()
        val format = java.text.SimpleDateFormat("HH:mm:ss", java.util.Locale.getDefault())
        val density = context.resources.displayMetrics.density
        fun dp(value: Int) = (value * density).toInt()
        val column = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(24), dp(8), dp(24), dp(8))
        }
        if (entries.isEmpty()) {
            column.addView(
                TextView(context).apply {
                    setText(R.string.macro_history_empty)
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
                }
            )
        }
        for (entry in entries) {
            val failed = entry.result.isFailure || entry.result == MacroResult.NOT_CONNECTED ||
                entry.result == MacroResult.NEEDS_HOST || entry.result == MacroResult.INVALID
            column.addView(
                TextView(context).apply {
                    text = context.getString(
                        R.string.macro_history_line, format.format(java.util.Date(entry.timeMs)), entry.label
                    )
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
                    setPadding(0, dp(8), 0, 0)
                }
            )
            column.addView(
                TextView(context).apply {
                    val outcome = pad.resultText(entry.result)
                    text = if (entry.message.isEmpty()) outcome else {
                        context.getString(R.string.macro_history_outcome, outcome, entry.message)
                    }
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
                    if (failed) setTextColor(ContextCompat.getColor(context, R.color.ud_danger))
                    setTextIsSelectable(true)
                }
            )
        }
        MaterialAlertDialogBuilder(context)
            .setTitle(R.string.macro_history_title)
            .setView(ScrollView(context).apply { addView(column) })
            .setPositiveButton(android.R.string.ok, null)
            .apply {
                if (entries.isNotEmpty()) setNeutralButton(R.string.macro_history_clear) { _, _ -> MacroHistory.shared.clear() }
            }
            .show()
    }

    /** A small square showing one icon. */
    @SuppressLint("ViewConstructor")
    private class IconSwatch(context: Context, val icon: String) : View(context) {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        var chosen = false
            set(value) {
                field = value
                invalidate()
            }

        override fun onDraw(canvas: Canvas) {
            val density = resources.displayMetrics.density
            if (chosen) {
                paint.style = Paint.Style.STROKE
                paint.strokeWidth = 2f * density
                paint.color = ContextCompat.getColor(context, R.color.ud_gold)
                canvas.drawRect(density, density, width - density, height - density, paint)
            }
            paint.color = ContextCompat.getColor(context, R.color.ud_text)
            if (icon.isNotEmpty()) {
                MacroIcons.draw(canvas, icon, width / 2f, height / 2f, minOf(width, height) * 0.6f, paint)
            }
        }
    }

    /**
     * The tile editor: label, second line, what the tile does (a shortcut or a sequence,
     * text, or something the device does), icon, colour, size, page and group.
     * [onSave] gets the edited button; [onDelete] is null for a new tile.
     */
    fun editTile(
        context: Context,
        current: MacroButton,
        isNew: Boolean,
        pages: List<String>,
        onSave: (MacroButton) -> Unit,
        onDelete: (() -> Unit)?
    ) {
        val density = context.resources.displayMetrics.density
        fun dp(value: Int) = (value * density).toInt()
        val column = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(24), dp(8), dp(24), dp(8))
        }
        fun caption(text: Int): TextView = TextView(context).apply {
            setText(text)
            TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
            setPadding(0, dp(14), 0, 0)
        }
        fun note(text: Int): TextView = TextView(context).apply {
            setText(text)
            TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
        }
        fun field(value: String, hint: Int? = null, multiline: Boolean = false): EditText = EditText(context).apply {
            setText(value)
            hint?.let { setHint(it) }
            if (multiline) {
                inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                    InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                minLines = 2
                maxLines = 6
            } else {
                inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                setSingleLine()
            }
        }

        val label = field(current.label)
        column.addView(caption(R.string.macro_label))
        column.addView(label)
        val sub = field(current.sub, R.string.macro_edit_sub_hint)
        column.addView(caption(R.string.macro_edit_sub))
        column.addView(sub)

        // What the tile does.
        column.addView(caption(R.string.macro_edit_action))
        val kinds = RadioGroup(context).apply { orientation = RadioGroup.VERTICAL }
        val kindIds = intArrayOf(View.generateViewId(), View.generateViewId(), View.generateViewId())
        val kindLabels = intArrayOf(R.string.macro_edit_kind_keys, R.string.macro_edit_kind_text, R.string.macro_edit_kind_local)
        for (i in 0..2) {
            kinds.addView(RadioButton(context).apply {
                id = kindIds[i]
                setText(kindLabels[i])
            })
        }
        column.addView(kinds)

        val keysBox = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        val keys = field(current.keys, R.string.macro_keys_hint)
        keysBox.addView(keys)
        keysBox.addView(note(R.string.macro_keys_help))
        val repeat = MaterialCheckBox(context).apply {
            setText(R.string.macro_edit_repeat)
            isChecked = current.repeat
        }
        keysBox.addView(repeat)
        column.addView(keysBox)

        val textBox = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        val text = field(current.text, R.string.macro_edit_text_hint, multiline = true)
        textBox.addView(text)
        textBox.addView(note(R.string.macro_edit_text_help))
        column.addView(textBox)

        val localBox = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        var local = current.local.ifEmpty { MacroLocal.PAGE_NEXT }
        val localNames = context.resources.getStringArray(R.array.macro_local_entries)
        val localButton = MaterialButton(
            context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
        )
        val pageName = field(MacroLocal.pageOf(local).orEmpty(), R.string.macro_edit_local_page_hint)
        fun showLocal() {
            val index = if (MacroLocal.pageOf(local) != null || local == MacroLocal.PAGE_PREFIX) {
                MacroLocal.ALL.indexOf(MacroLocal.PAGE_PREFIX)
            } else {
                MacroLocal.ALL.indexOf(local).coerceAtLeast(0)
            }
            localButton.text = localNames.getOrNull(index) ?: local
            // The page name is only asked for "Go to a page"; shown disabled otherwise.
            pageName.isEnabled = MacroLocal.ALL[index] == MacroLocal.PAGE_PREFIX
        }
        localButton.setOnClickListener {
            MaterialAlertDialogBuilder(context)
                .setTitle(R.string.macro_edit_kind_local)
                .setItems(localNames) { _, which ->
                    local = MacroLocal.ALL.getOrElse(which) { MacroLocal.PAGE_NEXT }
                    showLocal()
                }
                .show()
        }
        showLocal()
        localBox.addView(localButton)
        localBox.addView(pageName)
        if (pages.any { it.isNotEmpty() }) {
            localBox.addView(
                TextView(context).apply {
                    this.text = context.getString(
                        R.string.macro_edit_pages_known, pages.filter { it.isNotEmpty() }.joinToString(", ")
                    )
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
                }
            )
        }
        column.addView(localBox)

        fun showKind(id: Int) {
            keysBox.visibility = if (id == kindIds[0]) View.VISIBLE else View.GONE
            textBox.visibility = if (id == kindIds[1]) View.VISIBLE else View.GONE
            localBox.visibility = if (id == kindIds[2]) View.VISIBLE else View.GONE
        }
        kinds.setOnCheckedChangeListener { _, id -> showKind(id) }
        kinds.check(
            when (current.kind) {
                MacroKind.TEXT -> kindIds[1]
                MacroKind.LOCAL -> kindIds[2]
                else -> kindIds[0]
            }
        )
        showKind(kinds.checkedRadioButtonId)

        // Icon.
        column.addView(caption(R.string.macro_edit_icon))
        var icon = current.icon
        val iconGrid = GridLayout(context).apply { columnCount = 8 }
        val swatches = ArrayList<IconSwatch>()
        fun paintIcons() {
            for (swatch in swatches) swatch.chosen = swatch.icon == icon
        }
        // The first square is "no icon". An icon this app does not know is kept unless changed.
        for (name in listOf("") + MacroIcons.NAMES) {
            val swatch = IconSwatch(context, name).apply {
                contentDescription = name.ifEmpty { context.getString(R.string.macro_edit_icon_none) }
                setOnClickListener {
                    icon = name
                    paintIcons()
                }
            }
            swatches.add(swatch)
            iconGrid.addView(swatch, GridLayout.LayoutParams().apply {
                width = dp(36)
                height = dp(36)
            })
        }
        paintIcons()
        column.addView(iconGrid)

        // Colour.
        column.addView(caption(R.string.macro_colour))
        var color = MacroPadFormat.colorOf(current.color)
        val colorRow = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL }
        val colorCards = ArrayList<MaterialCardView>()
        fun paintColors() {
            colorCards.forEachIndexed { i, card ->
                card.strokeWidth = if (MacroPadFormat.COLORS[i] == color) dp(3) else dp(1)
            }
        }
        for (name in MacroPadFormat.COLORS) {
            val card = MaterialCardView(context).apply {
                setCardBackgroundColor(colorFor(context, name))
                strokeColor = ContextCompat.getColor(context, R.color.ud_text)
                radius = dp(6).toFloat()
                contentDescription = name
                setOnClickListener {
                    color = name
                    paintColors()
                }
            }
            colorCards.add(card)
            colorRow.addView(card, LinearLayout.LayoutParams(dp(34), dp(34)).apply { setMargins(0, dp(6), dp(6), 0) })
        }
        paintColors()
        column.addView(colorRow)

        // Size in cells.
        var w = current.w
        var h = current.h
        fun stepper(captionText: Int, get: () -> Int, set: (Int) -> Unit) {
            val row = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(8), 0, 0)
            }
            val value = TextView(context).apply {
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Title)
                gravity = Gravity.CENTER
                minWidth = dp(40)
                this.text = get().toString()
            }
            fun step(textRes: Int, by: Int) = MaterialButton(
                context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
            ).apply {
                setText(textRes)
                minWidth = dp(48)
                minimumWidth = dp(48)
                setOnClickListener {
                    set((get() + by).coerceIn(1, MacroPadFormat.MAX_SPAN))
                    value.text = get().toString()
                }
            }
            row.addView(
                TextView(context).apply {
                    setText(captionText)
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
                },
                LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            )
            row.addView(step(R.string.macro_layout_less, -1))
            row.addView(value)
            row.addView(step(R.string.macro_layout_more, 1))
            column.addView(row)
        }
        stepper(R.string.macro_edit_width, { w }) { w = it }
        stepper(R.string.macro_edit_height, { h }) { h = it }

        val page = field(current.page, R.string.macro_edit_page_hint)
        column.addView(caption(R.string.macro_edit_page))
        column.addView(page)
        val group = field(current.group, R.string.macro_edit_group_hint)
        column.addView(caption(R.string.macro_edit_group))
        column.addView(group)

        val builder = MaterialAlertDialogBuilder(context)
            .setTitle(if (isNew) R.string.macro_add else R.string.macro_edit_button)
            .setView(ScrollView(context).apply { addView(column) })
            .setPositiveButton(R.string.macro_save, null)
            .setNegativeButton(android.R.string.cancel, null)
        if (onDelete != null) builder.setNeutralButton(R.string.macro_delete) { _, _ -> onDelete() }
        val dialog = builder.create()
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                val kind = kinds.checkedRadioButtonId
                var newKeys = ""
                var newText = ""
                var newLocal = ""
                when (kind) {
                    kindIds[1] -> {
                        newText = text.text.toString()
                        if (newText.isEmpty()) {
                            text.error = context.getString(R.string.macro_edit_text_empty)
                            return@setOnClickListener
                        }
                    }
                    kindIds[2] -> {
                        newLocal = if (pageName.isEnabled) MacroLocal.PAGE_PREFIX + pageName.text.toString().trim() else local
                        if (!MacroLocal.isKnown(newLocal)) {
                            pageName.error = context.getString(R.string.macro_edit_local_page_empty)
                            return@setOnClickListener
                        }
                    }
                    else -> {
                        newKeys = keys.text.toString().trim()
                        // An empty shortcut parses, but a button that sends nothing is a mistake.
                        if (newKeys.isEmpty() || Macro.parse(newKeys).isNullOrEmpty()) {
                            keys.error = context.getString(R.string.macro_keys_invalid)
                            return@setOnClickListener
                        }
                    }
                }
                val fallback = when {
                    newKeys.isNotEmpty() -> newKeys
                    newText.isNotEmpty() -> newText.take(16)
                    else -> MacroPadView.localName(context, newLocal)
                }
                onSave(
                    current.copy(
                        label = label.text.toString().trim().ifEmpty { fallback },
                        keys = newKeys,
                        // A colour this app does not know is kept until another is chosen.
                        color = if (color == MacroPadFormat.colorOf(current.color)) current.color else color,
                        icon = icon,
                        page = page.text.toString().trim(),
                        group = group.text.toString().trim(),
                        w = w,
                        h = h,
                        text = newText,
                        local = newLocal,
                        hostAction = "",
                        repeat = repeat.isChecked && kind == kindIds[0],
                        managed = false,
                        sub = sub.text.toString().trim()
                    )
                )
                dialog.dismiss()
            }
        }
        dialog.show()
    }
}
