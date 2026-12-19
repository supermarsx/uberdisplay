package com.supermarsx.uberdisplay.settings

import android.content.Context
import android.content.SharedPreferences
import android.text.Editable
import android.text.SpannableString
import android.text.Spanned
import android.text.TextWatcher
import android.text.style.RelativeSizeSpan
import android.util.AttributeSet
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.CheckedTextView
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.preference.ListPreference
import androidx.preference.PreferenceFragmentCompat
import androidx.preference.TwoStatePreference
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.BoardOptions
import com.supermarsx.uberdisplay.input.HostKeyboardLayout
import com.supermarsx.uberdisplay.input.KeyOutput
import com.supermarsx.uberdisplay.input.KeyboardLocale
import com.supermarsx.uberdisplay.input.KeyboardLocaleSet
import com.supermarsx.uberdisplay.input.KeyboardStyle
import com.supermarsx.uberdisplay.input.KeyboardSwitcher
import com.supermarsx.uberdisplay.input.RemoteText

/**
 * The "Keyboard language / layout" setting. It is a list preference (so reset, the changed
 * marker, search and profile sync treat it as one) whose choices are the shipped layouts and
 * whose dialog has a search box, because the list is long.
 */
class KeyboardLocalePreference @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : ListPreference(context, attrs) {
    init {
        val set = KeyboardLocaleSet.get(context)
        entries = (listOf(context.getString(R.string.kbd_locale_auto)) + set.sorted.map { it.name }).toTypedArray()
        entryValues = (listOf(KeyboardLocaleSet.AUTO) + set.sorted.map { it.id }).toTypedArray()
        summaryProvider = SummaryProvider<KeyboardLocalePreference> { KeyboardLocaleUi.summary(context, sharedPreferences) }
    }

    override fun onClick() {
        KeyboardLocaleUi.show(context, value ?: KeyboardLocaleSet.AUTO) { picked ->
            if (callChangeListener(picked)) value = picked
        }
    }
}

/**
 * "Layouts to switch between": the layouts the language key on the keyboard steps through,
 * in order, stored as comma separated ids. Empty (the default) means the layout in use and
 * the usual one for the language of the device.
 */
class KeyboardLocaleListPreference @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : ListPreference(context, attrs) {
    init {
        // The value is a list of ids, not one of a fixed set of entries.
        entries = arrayOf()
        entryValues = arrayOf()
        summaryProvider = SummaryProvider<KeyboardLocaleListPreference> {
            val prefs = sharedPreferences
            val set = KeyboardLocaleSet.get(context)
            val names = if (prefs == null) emptyList() else {
                KeyboardLocaleUi.enabledIds(context, prefs).mapNotNull { set.byId(it)?.name }
            }
            context.getString(
                if (KeyboardSwitcher.ids(value).isEmpty()) R.string.kbd_enabled_summary_default
                else R.string.kbd_enabled_summary,
                names.joinToString(", ")
            )
        }
    }

    override fun onClick() {
        val prefs = sharedPreferences ?: return
        KeyboardLocaleUi.showEnabledEditor(context, KeyboardLocaleUi.enabledIds(context, prefs)) { ids ->
            val next = KeyboardSwitcher.join(ids)
            if (callChangeListener(next)) {
                value = next
                notifyChanged()
            }
        }
    }
}

/** The searchable layout list and the wording around the keyboard language. */
object KeyboardLocaleUi {
    /** A layout with its board: "German (ISO)". */
    fun nameWithBoard(context: Context, layout: KeyboardLocale): String =
        context.getString(R.string.kbd_locale_name_board, layout.name, layout.physicalName)

    /** One line saying which layout is in use and why, then the note of an input-method language. */
    fun summary(context: Context, prefs: SharedPreferences?): String {
        val resolved = prefs?.let { KeyboardLocaleSet.current(context, it) } ?: return ""
        val name = nameWithBoard(context, resolved.layout)
        // "Matches the PC: Portuguese (Portugal) (ISO)", or why it does not.
        val line = context.getString(
            when (resolved.origin) {
                KeyboardLocaleSet.Origin.CHOSEN -> R.string.kbd_locale_summary_chosen
                KeyboardLocaleSet.Origin.PC -> R.string.kbd_locale_summary_pc
                KeyboardLocaleSet.Origin.PC_CLOSE -> R.string.kbd_locale_summary_pc_close
                KeyboardLocaleSet.Origin.PC_UNMATCHED -> R.string.kbd_locale_summary_pc_unmatched
                KeyboardLocaleSet.Origin.DEVICE_LANGUAGE -> R.string.kbd_locale_summary_device
                KeyboardLocaleSet.Origin.DEFAULT -> R.string.kbd_locale_summary_default
            },
            name, resolved.hostKlid.orEmpty().uppercase()
        )
        val note = imeNote(context, resolved.layout)
        return if (note == null) line else "$line $note"
    }

    fun imeNote(context: Context, layout: KeyboardLocale): String? = when (layout.ime) {
        "ja" -> context.getString(R.string.kbd_locale_ime_ja)
        "ko" -> context.getString(R.string.kbd_locale_ime_ko)
        "zh" -> context.getString(R.string.kbd_locale_ime_zh)
        else -> null
    }

    private class Row(val value: String, val title: String, val detail: String, val header: Boolean = false)

    private fun prefsOf(context: Context): SharedPreferences =
        androidx.preference.PreferenceManager.getDefaultSharedPreferences(context)

    /** The layouts the language key steps through, as stored or by default. */
    fun enabledIds(context: Context, prefs: SharedPreferences, mode: String = KeyboardSwitcher.MODE_KEYBOARD): List<String> {
        val set = KeyboardLocaleSet.get(context)
        val locale = context.resources.configuration.locales[0]
        return KeyboardSwitcher.enabled(
            prefs.getString(KeyboardSwitcher.PREF_ENABLED, ""),
            KeyboardLocaleSet.current(context, prefs, mode)?.layout?.id,
            set.forLocale(locale.language, locale.country, locale.script)?.id
        ) { set.byId(it) != null }
    }

    /**
     * What the layout list is shown for. [showAuto] offers "Match the PC" first; [reminder]
     * replaces the explanation above the search box; [above] is put between the two (the
     * quick choices of the picker on the keyboard); [settings] adds a button that opens the
     * keyboard settings.
     */
    class ListOptions(
        val showAuto: Boolean = true,
        val reminder: Int = R.string.kbd_locale_explain,
        val above: View? = null,
        val settings: Boolean = false,
        val mode: String = KeyboardSwitcher.MODE_KEYBOARD
    )

    /**
     * Shows the layouts with a search box; [onPick] gets `auto` or a layout id. Without a
     * search the list has the layouts being switched between first, then the favourites, the
     * recent ones and every layout under its region or script. The star on a row keeps it as
     * a favourite.
     */
    fun show(context: Context, current: String, options: ListOptions = ListOptions(), onPick: (String) -> Unit) {
        val set = KeyboardLocaleSet.get(context)
        val prefs = prefsOf(context)
        var favorites = KeyboardSwitcher.ids(prefs.getString(KeyboardSwitcher.PREF_FAVORITES, ""))
        val recents = KeyboardSwitcher.ids(prefs.getString(KeyboardSwitcher.PREF_RECENTS, ""))
        val enabled = enabledIds(context, prefs, options.mode)

        fun item(layout: KeyboardLocale) =
            Row(layout.id, layout.name, "${layout.detail} \u00B7 ${layout.physicalName}")
        fun section(title: Int, ids: List<String>): List<Row> {
            val layouts = ids.mapNotNull { set.byId(it) }
            return if (layouts.isEmpty()) emptyList()
            else listOf(Row("", context.getString(title), "", header = true)) + layouts.map { item(it) }
        }
        fun rows(query: String): List<Row> {
            if (query.isNotBlank()) return set.search(query).map { item(it) }
            val out = ArrayList<Row>()
            if (options.showAuto) {
                out.add(
                    Row(
                        KeyboardLocaleSet.AUTO, context.getString(R.string.kbd_locale_auto),
                        context.getString(R.string.kbd_locale_auto_detail)
                    )
                )
            }
            out.addAll(section(R.string.kbd_locale_head_enabled, enabled))
            out.addAll(section(R.string.kbd_locale_head_favorites, favorites))
            out.addAll(section(R.string.kbd_locale_head_recent, recents))
            for ((group, layouts) in set.grouped()) {
                out.add(Row("", group.ifEmpty { context.getString(R.string.kbd_locale_head_other) }, "", header = true))
                layouts.mapTo(out) { item(it) }
            }
            return out
        }

        val density = context.resources.displayMetrics.density
        val pad = (20 * density).toInt()
        val inflater = LayoutInflater.from(context)
        var shown = rows("")
        val gold = androidx.core.content.ContextCompat.getColor(context, R.color.ud_gold)
        val muted = androidx.core.content.ContextCompat.getColor(context, R.color.ud_muted)

        val adapter = object : BaseAdapter() {
            override fun getCount() = shown.size
            override fun getItem(position: Int) = shown[position]
            override fun getItemId(position: Int) = position.toLong()
            override fun getViewTypeCount() = 2
            override fun getItemViewType(position: Int) = if (shown[position].header) 1 else 0
            override fun areAllItemsEnabled() = false
            override fun isEnabled(position: Int) = !shown[position].header
            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val row = shown[position]
                if (row.header) {
                    val head = (convertView as? TextView) ?: TextView(context).apply {
                        setPadding(pad, (14 * density).toInt(), pad, (4 * density).toInt())
                        setTextColor(gold)
                        textSize = 13f
                        isAllCaps = true
                    }
                    head.text = row.title
                    return head
                }
                val line = (convertView as? LinearLayout) ?: LinearLayout(context).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = android.view.Gravity.CENTER_VERTICAL
                    val text = inflater.inflate(R.layout.ud_dialog_item_single, this, false) as CheckedTextView
                    text.background = null
                    text.maxLines = 3
                    addView(text, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
                    val star = TextView(context).apply {
                        gravity = android.view.Gravity.CENTER
                        textSize = 20f
                        isFocusable = false
                    }
                    addView(star, LinearLayout.LayoutParams((52 * density).toInt(), (52 * density).toInt()))
                }
                val view = line.getChildAt(0) as CheckedTextView
                val star = line.getChildAt(1) as TextView
                // Two lines; each keeps its own direction, so right-to-left names read correctly.
                val text = SpannableString(row.title + "\n" + row.detail)
                text.setSpan(
                    RelativeSizeSpan(0.8f), row.title.length + 1, text.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE
                )
                view.text = text
                view.isChecked = row.value == current
                val starred = row.value in favorites
                star.visibility = if (row.value == KeyboardLocaleSet.AUTO) View.INVISIBLE else View.VISIBLE
                star.text = if (starred) "\u2605" else "\u2606"
                star.setTextColor(if (starred) gold else muted)
                star.contentDescription = context.getString(
                    if (starred) R.string.kbd_locale_unfavorite else R.string.kbd_locale_favorite
                )
                star.setOnClickListener {
                    // The row stays where it is; the Favourites heading follows on the next opening.
                    favorites = KeyboardSwitcher.toggle(favorites, row.value)
                    prefs.edit().putString(KeyboardSwitcher.PREF_FAVORITES, KeyboardSwitcher.join(favorites)).apply()
                    notifyDataSetChanged()
                }
                return line
            }
        }

        val search = EditText(context).apply {
            setHint(R.string.kbd_locale_search_hint)
            setSingleLine()
            inputType = android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            imeOptions = android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
        }
        val explain = TextView(context).apply {
            setText(options.reminder)
            setPadding(0, 0, 0, (8 * density).toInt())
        }
        val empty = TextView(context).apply {
            setText(R.string.kbd_locale_none_found)
            setPadding(0, pad, 0, pad)
            visibility = View.GONE
        }
        val list = ListView(context).apply {
            this.adapter = adapter
            divider = null
            choiceMode = ListView.CHOICE_MODE_NONE
        }
        val top = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, (8 * density).toInt(), pad, 0)
            addView(explain)
            options.above?.let { addView(it) }
            addView(search)
            addView(empty)
        }
        val body = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            addView(top)
            addView(list, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        }

        val builder = MaterialAlertDialogBuilder(context)
            .setTitle(R.string.kbd_locale_title)
            .setView(body)
            .setNegativeButton(android.R.string.cancel, null)
        if (options.settings) {
            builder.setNeutralButton(R.string.kbd_switch_settings) { _, _ ->
                context.startActivity(
                    android.content.Intent(context, SettingsActivity::class.java)
                        .putExtra(SettingsActivity.EXTRA_TAB, R.xml.prefs_input)
                )
            }
        }
        val dialog = builder.create()

        search.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                shown = rows(s?.toString().orEmpty())
                empty.visibility = if (shown.isEmpty()) View.VISIBLE else View.GONE
                adapter.notifyDataSetChanged()
            }
        })
        list.setOnItemClickListener { _, _, position, _ ->
            onPick(shown[position].value)
            dialog.dismiss()
        }
        dialog.show()
    }

    /**
     * The picker opened from the keyboard itself (a long press on the language key, the
     * Language button, the session menu). It changes the layout of [keyboard] at once and
     * offers the physical form, the style and the size beside it.
     */
    fun showSwitcher(keyboard: com.supermarsx.uberdisplay.input.PcKeyboardView) {
        val context = keyboard.context
        val prefs = prefsOf(context)
        val density = context.resources.displayMetrics.density
        val quick = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, 0, 0, (4 * density).toInt())
        }
        fun choice(title: Int, key: String, default: String, entries: Int, values: Int) {
            val names = context.resources.getStringArray(entries)
            val ids = context.resources.getStringArray(values)
            val button = com.google.android.material.button.MaterialButton(
                context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
            )
            fun render() {
                val at = ids.indexOf(prefs.getString(key, default)).coerceAtLeast(0)
                button.text = context.getString(R.string.kbd_switch_choice, context.getString(title), names[at])
            }
            render()
            button.isAllCaps = false
            button.maxLines = 2
            button.setOnClickListener {
                MaterialAlertDialogBuilder(context)
                    .setTitle(title)
                    .setSingleChoiceItems(names, ids.indexOf(prefs.getString(key, default))) { dialog, which ->
                        prefs.edit().putString(key, ids[which]).apply()
                        keyboard.releaseAll()
                        keyboard.applyPrefs(prefs)
                        render()
                        dialog.dismiss()
                    }
                    .setNegativeButton(android.R.string.cancel, null)
                    .show()
            }
            quick.addView(
                button,
                LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                    marginEnd = (6 * density).toInt()
                }
            )
        }
        choice(
            R.string.kbd_physical_title, BoardOptions.PREF_PHYSICAL, BoardOptions.AUTO,
            R.array.kbd_physical_short, R.array.kbd_physical_values
        )
        choice(
            R.string.kbd_style_title, BoardOptions.PREF_STYLE, BoardOptions.AUTO,
            R.array.kbd_style_short, R.array.kbd_style_values
        )
        choice(R.string.kbd_size_title, "kbd_layout", "auto", R.array.kbd_size_short, R.array.kbd_size_values)

        val current = KeyboardLocaleSet.current(context, prefs, keyboard.localeMode)?.layout?.id ?: KeyboardLocaleSet.AUTO
        show(
            context, current,
            ListOptions(
                showAuto = false, reminder = R.string.kbd_switch_reminder, above = quick, settings = true,
                mode = keyboard.localeMode
            )
        ) { picked -> keyboard.switchLayout(picked) }
    }

    /**
     * The editor of "Layouts to switch between": the layouts in the order the language key
     * steps through them. A row moves up, moves down or is removed; Add opens the layout list.
     */
    fun showEnabledEditor(context: Context, start: List<String>, onChange: (List<String>) -> Unit) {
        val set = KeyboardLocaleSet.get(context)
        var ids = start
        val density = context.resources.displayMetrics.density
        val pad = (20 * density).toInt()
        val adapter = object : BaseAdapter() {
            override fun getCount() = ids.size
            override fun getItem(position: Int) = ids[position]
            override fun getItemId(position: Int) = position.toLong()
            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val view = (convertView as? TextView) ?: TextView(context).apply {
                    setPadding(pad, (12 * density).toInt(), pad, (12 * density).toInt())
                    textSize = 16f
                }
                val layout = set.byId(ids[position])
                view.text = context.getString(
                    R.string.kbd_enabled_row, position + 1, layout?.let { nameWithBoard(context, it) } ?: ids[position]
                )
                return view
            }
        }
        val hint = TextView(context).apply {
            setText(R.string.kbd_enabled_hint)
            setPadding(pad, (8 * density).toInt(), pad, (8 * density).toInt())
        }
        val list = ListView(context).apply { this.adapter = adapter }
        val body = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            addView(hint)
            addView(list, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        }
        fun changed(next: List<String>) {
            ids = next
            adapter.notifyDataSetChanged()
            onChange(ids)
        }
        val dialog = MaterialAlertDialogBuilder(context)
            .setTitle(R.string.kbd_enabled_title)
            .setView(body)
            .setPositiveButton(R.string.kbd_enabled_add, null)
            .setNegativeButton(R.string.kbd_enabled_done, null)
            .create()
        list.setOnItemClickListener { _, _, position, _ ->
            val actions = arrayOf(
                context.getString(R.string.kbd_enabled_up), context.getString(R.string.kbd_enabled_down),
                context.getString(R.string.kbd_enabled_remove)
            )
            MaterialAlertDialogBuilder(context)
                .setTitle(set.byId(ids[position])?.name ?: ids[position])
                .setItems(actions) { _, which ->
                    when (which) {
                        0 -> changed(KeyboardSwitcher.move(ids, position, -1))
                        1 -> changed(KeyboardSwitcher.move(ids, position, 1))
                        // The last layout stays: the key needs one to show.
                        else -> if (ids.size > 1) changed(ids - ids[position])
                    }
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }
        dialog.show()
        // Add keeps the editor open.
        dialog.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            show(context, "", ListOptions(showAuto = false)) { picked ->
                if (picked !in ids) changed(ids + picked)
            }
        }
    }

    /**
     * Input settings: "Type the characters shown" is offered while no PC is connected (its
     * support is not known then) and with a host that accepts typed characters; with a
     * connected host that does not, it is shown disabled with the reason.
     */
    fun wire(fragment: PreferenceFragmentCompat) {
        val typed = fragment.findPreference<TwoStatePreference>(KeyboardLocaleSet.PREF_TYPE_CHARS) ?: return
        fun update() {
            val unsupported = RemoteText.hostSupport() == false
            typed.isEnabled = !unsupported
            typed.setSummary(
                if (unsupported) R.string.kbd_type_chars_unsupported else R.string.kbd_type_chars_summary
            )
        }
        update()
        fragment.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onResume(owner: LifecycleOwner) = update()
        })
        wireModifiers(fragment)
    }

    /**
     * "What the PC runs" says what Automatic comes to, and "Command acts as" states the
     * mapping in use; where the board and the PC are of the same kind nothing is remapped
     * and it is shown disabled with that reason.
     */
    private fun wireModifiers(fragment: PreferenceFragmentCompat) {
        val context = fragment.requireContext()
        val prefs = fragment.preferenceManager.sharedPreferences ?: return
        val hostOs = fragment.findPreference<ListPreference>(BoardOptions.PREF_HOST_OS)
        val commandAs = fragment.findPreference<ListPreference>(BoardOptions.PREF_COMMAND_AS)
        hostOs?.summaryProvider = null
        commandAs?.summaryProvider = null

        fun update() {
            val setting = prefs.getString(BoardOptions.PREF_HOST_OS, BoardOptions.AUTO)
            val reported = HostKeyboardLayout.os
            hostOs?.summary = when {
                setting != BoardOptions.AUTO -> hostOs?.entry
                reported in 1..3 -> context.getString(
                    R.string.kbd_host_os_reported, context.resources.getStringArray(R.array.kbd_host_os_names)[reported - 1]
                )
                else -> context.getString(R.string.kbd_host_os_unknown)
            }
            val layout = KeyboardLocaleSet.current(context, prefs)?.layout
            val apple = BoardOptions.style(
                prefs.getString(BoardOptions.PREF_STYLE, BoardOptions.AUTO), layout,
                prefs.getString("kbd_layout", "auto") ?: "auto"
            ) == KeyboardStyle.APPLE
            val mac = BoardOptions.hostIsMac(setting, reported)
            val ctrl = prefs.getString(BoardOptions.PREF_COMMAND_AS, KeyOutput.COMMAND_AS_CTRL) != KeyOutput.COMMAND_AS_WIN
            commandAs?.isEnabled = apple != mac
            commandAs?.setSummary(
                when {
                    apple == mac -> R.string.kbd_cmd_as_same
                    apple && ctrl -> R.string.kbd_cmd_as_apple_ctrl
                    apple -> R.string.kbd_cmd_as_apple_win
                    ctrl -> R.string.kbd_cmd_as_pc_ctrl
                    else -> R.string.kbd_cmd_as_pc_win
                }
            )
        }
        update()
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key != null && key.startsWith("kbd_")) update()
        }
        fragment.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onResume(owner: LifecycleOwner) {
                prefs.registerOnSharedPreferenceChangeListener(listener)
                update()
            }

            override fun onPause(owner: LifecycleOwner) {
                prefs.unregisterOnSharedPreferenceChangeListener(listener)
            }
        })
    }
}
