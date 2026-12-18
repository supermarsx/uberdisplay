package com.supermarsx.uberdisplay.ui

import android.os.Bundle
import android.text.InputType
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.widget.TextViewCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroButton
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.sync.DeviceSync
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** A grid of user-defined shortcut buttons that fire on the PC. */
class MacroDeckActivity : AppCompatActivity() {
    private lateinit var repository: MacroRepository
    private lateinit var buttons: MutableList<MacroButton>
    private lateinit var grid: RecyclerView
    private lateinit var layoutManager: GridLayoutManager
    private lateinit var dot: View
    private lateinit var status: TextView
    private lateinit var editButton: MaterialButton
    private lateinit var addButton: View
    private var editing = false
    private val adapter = DeckAdapter()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppServices.init(this)
        setContentView(R.layout.activity_macro_deck)
        Backdrop.install(this, R.drawable.bg_macro)

        repository = MacroRepository(this)
        buttons = repository.load()
        dot = findViewById(R.id.macroDot)
        status = findViewById(R.id.macroStatus)
        editButton = findViewById(R.id.macroEdit)
        addButton = findViewById(R.id.macroAdd)
        grid = findViewById(R.id.macroGrid)
        layoutManager = GridLayoutManager(this, 3)
        grid.layoutManager = layoutManager
        grid.adapter = adapter
        grid.addOnLayoutChangeListener { _, left, _, right, _, _, _, _, _ -> fitColumns(right - left) }

        editButton.setOnClickListener {
            editing = !editing
            editButton.setText(if (editing) R.string.frame_done else R.string.macro_edit)
            addButton.visibility = if (editing) View.VISIBLE else View.GONE
            adapter.notifyDataSetChanged()
        }
        addButton.setOnClickListener { edit(-1) }
        findViewById<View>(R.id.macroRotate).setOnClickListener { SessionUi.rotate(this) }
        findViewById<View>(R.id.macroClose).setOnClickListener { finish() }
    }

    private fun fitColumns(widthPx: Int) {
        val density = resources.displayMetrics.density
        val wanted = when (SessionUi.prefs(this).getString("macro_size", "medium")) {
            "small" -> 112
            "large" -> 208
            else -> 152
        }
        val columns = (widthPx / (wanted * density)).toInt().coerceIn(2, 12)
        if (layoutManager.spanCount != columns) {
            // Changing the span count mid-layout is not allowed.
            grid.post { layoutManager.spanCount = columns }
        }
    }

    override fun onStart() {
        super.onStart()
        SessionUi.ensureStarted(this)
        DeviceSync.addAppliedListener(profileApplied)
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                while (isActive) {
                    render(SessionUi.link())
                    delay(500)
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        SessionUi.applyDisplayPrefs(this)
        if (grid.width > 0) fitColumns(grid.width)
    }

    override fun onStop() {
        super.onStop()
        DeviceSync.removeAppliedListener(profileApplied)
        // A theme change rebuilds this screen; the PC stays connected through it.
        if (!isChangingConfigurations) SessionUi.release(this)
    }

    // A profile pushed by the PC while the pad is open: show the pad it brought.
    @android.annotation.SuppressLint("NotifyDataSetChanged")
    private val profileApplied: (Set<String>) -> Unit = { changed ->
        if (com.supermarsx.uberdisplay.sync.SyncedSettings.MACRO_DECK_KEY in changed) {
            buttons = repository.load()
            adapter.notifyDataSetChanged()
        }
        if (grid.width > 0) fitColumns(grid.width)
        if (Backdrop.affectedBy(changed)) Backdrop.refresh(this)
    }

    private fun render(link: SessionUi.Link) {
        SessionUi.setDot(dot, link)
        status.text = when (link) {
            SessionUi.Link.LINKED -> SessionUi.withHost(this, getString(R.string.macro_ready))
            else -> SessionUi.waitingText(this)
        }
    }

    private fun press(view: View, button: MacroButton) {
        val prefs = SessionUi.prefs(this)
        if (prefs.getBoolean("kbd_haptics", true)) {
            view.performHapticFeedback(
                com.supermarsx.uberdisplay.input.PcKeyboardView.hapticConstant(
                    prefs.getString("kbd_haptic_strength", "normal")
                )
            )
        }
        if (!Macro.run(button.keys)) {
            // Say which it is: nothing to send, or nowhere to send it.
            val reason = if (SessionUi.link() == SessionUi.Link.LINKED) {
                R.string.macro_keys_invalid
            } else {
                R.string.keyboard_not_connected
            }
            Toast.makeText(this, reason, Toast.LENGTH_SHORT).show()
        }
    }

    /** Opens the editor for the button at [index], or for a new one when it is -1. */
    private fun edit(index: Int) {
        val current = buttons.getOrNull(index) ?: MacroButton("", "")
        val density = resources.displayMetrics.density
        fun dp(value: Int) = (value * density).toInt()

        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(24), dp(8), dp(24), 0)
        }
        fun caption(text: Int) = TextView(this).apply {
            setText(text)
            TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
            setPadding(0, dp(12), 0, 0)
        }
        val label = EditText(this).apply {
            setText(current.label)
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            setSingleLine()
        }
        val keys = EditText(this).apply {
            setText(current.keys)
            setHint(R.string.macro_keys_hint)
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            setSingleLine()
        }
        column.addView(caption(R.string.macro_label))
        column.addView(label)
        column.addView(caption(R.string.macro_keys))
        column.addView(keys)
        column.addView(
            TextView(this).apply {
                setText(R.string.macro_keys_help)
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
            }
        )

        column.addView(caption(R.string.macro_colour))
        var color = current.color
        val swatches = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        val swatchViews = mutableListOf<MaterialCardView>()
        fun paintSwatches() {
            swatchViews.forEachIndexed { i, card ->
                card.strokeWidth = if (COLORS[i] == color) dp(3) else dp(1)
            }
        }
        for (name in COLORS) {
            val card = MaterialCardView(this).apply {
                setCardBackgroundColor(fillFor(name))
                strokeColor = ContextCompat.getColor(context, R.color.ud_text)
                radius = dp(8).toFloat()
                contentDescription = name
                setOnClickListener {
                    color = name
                    paintSwatches()
                }
            }
            swatchViews.add(card)
            swatches.addView(
                card,
                LinearLayout.LayoutParams(dp(44), dp(44)).apply { setMargins(0, dp(6), dp(8), 0) }
            )
        }
        paintSwatches()
        column.addView(swatches)

        val builder = MaterialAlertDialogBuilder(this)
            .setTitle(if (index < 0) R.string.macro_add else R.string.macro_edit_button)
            .setView(column)
            .setPositiveButton(R.string.macro_save, null)
            .setNegativeButton(android.R.string.cancel, null)
        if (index >= 0) builder.setNeutralButton(R.string.macro_delete) { _, _ ->
            buttons.removeAt(index)
            commit()
        }
        val dialog = builder.create()
        dialog.setOnShowListener {
            dialog.getButton(androidx.appcompat.app.AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                val text = keys.text.toString().trim()
                // An empty shortcut parses, but a button that sends nothing is a mistake.
                if (text.isEmpty() || Macro.parse(text).isNullOrEmpty()) {
                    keys.error = getString(R.string.macro_keys_invalid)
                    return@setOnClickListener
                }
                val updated = MacroButton(label.text.toString().trim().ifEmpty { text }, text, color)
                if (index < 0) buttons.add(updated) else buttons[index] = updated
                commit()
                dialog.dismiss()
            }
        }
        dialog.show()
    }

    private fun move(index: Int, by: Int) {
        val target = index + by
        if (target !in buttons.indices) return
        val item = buttons.removeAt(index)
        buttons.add(target, item)
        commit()
    }

    private fun commit() {
        repository.save(buttons)
        adapter.notifyDataSetChanged()
    }

    private fun fillFor(name: String): Int = ContextCompat.getColor(
        this,
        when (name) {
            "accent" -> R.color.ud_lapis
            "ok" -> R.color.ud_ok
            "gold" -> R.color.ud_gold
            "danger" -> R.color.ud_danger
            else -> R.color.ud_raised
        }
    )

    private inner class DeckAdapter : RecyclerView.Adapter<DeckAdapter.Holder>() {
        inner class Holder(
            val card: MaterialCardView,
            val label: TextView,
            val keys: TextView,
            val tools: LinearLayout
        ) : RecyclerView.ViewHolder(card)

        override fun getItemCount(): Int = buttons.size

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
            val density = resources.displayMetrics.density
            fun dp(value: Int) = (value * density).toInt()
            val context = parent.context
            val label = TextView(context).apply {
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Title)
                gravity = Gravity.CENTER
                maxLines = 2
            }
            val keys = TextView(context).apply {
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
                gravity = Gravity.CENTER
                maxLines = 1
                setPadding(0, dp(4), 0, 0)
            }
            val tools = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER
            }
            val column = LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                setPadding(dp(8), dp(8), dp(8), dp(8))
                addView(label)
                addView(keys)
                addView(tools)
            }
            val card = MaterialCardView(context).apply {
                // Same plate as the buttons: cut corners and a gold-leaf rule.
                radius = dp(6).toFloat()
                strokeWidth = dp(1)
                strokeColor = ContextCompat.getColor(context, R.color.ud_gold)
                cardElevation = 0f
                isClickable = true
                isFocusable = true
                addView(
                    column,
                    ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(104))
                )
                layoutParams = RecyclerView.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { setMargins(dp(5), dp(5), dp(5), dp(5)) }
            }
            return Holder(card, label, keys, tools)
        }

        override fun onBindViewHolder(holder: Holder, position: Int) {
            val button = buttons[position]
            val plain = button.color !in COLORS || button.color == "plain"
            val fill = fillFor(button.color)
            // Slightly see-through so the painting behind the pad shows.
            holder.card.setCardBackgroundColor(
                androidx.core.graphics.ColorUtils.setAlphaComponent(fill, if (plain) 215 else 235)
            )
            val ink = ContextCompat.getColor(
                this@MacroDeckActivity,
                when {
                    plain -> R.color.ud_text
                    button.color == "gold" -> R.color.ud_ink
                    else -> android.R.color.white
                }
            )
            holder.label.text = button.label
            holder.label.setTextColor(ink)
            holder.keys.text = button.keys
            holder.keys.setTextColor(ink)
            holder.keys.alpha = 0.8f
            holder.keys.visibility = if (editing) View.GONE else View.VISIBLE

            holder.tools.removeAllViews()
            holder.tools.visibility = if (editing) View.VISIBLE else View.GONE
            if (editing) {
                fun tool(text: String, description: Int, action: () -> Unit) {
                    holder.tools.addView(
                        TextView(this@MacroDeckActivity).apply {
                            this.text = text
                            textSize = 20f
                            setTextColor(ink)
                            contentDescription = getString(description)
                            val pad = (12 * resources.displayMetrics.density).toInt()
                            setPadding(pad, pad / 3, pad, pad / 3)
                            setOnClickListener { action() }
                        }
                    )
                }
                tool("←", R.string.macro_move_earlier) { move(holder.adapterPosition, -1) }
                tool("✎", R.string.macro_edit_button) {
                    // -1 would open the "add button" editor instead.
                    val index = holder.adapterPosition
                    if (index != RecyclerView.NO_POSITION) edit(index)
                }
                tool("→", R.string.macro_move_later) { move(holder.adapterPosition, 1) }
            }
            holder.card.setOnClickListener { view ->
                val index = holder.adapterPosition
                if (index == RecyclerView.NO_POSITION) return@setOnClickListener
                if (editing) edit(index) else press(view, buttons[index])
            }
        }
    }

    companion object {
        private val COLORS = listOf("plain", "accent", "ok", "gold", "danger")
    }
}
