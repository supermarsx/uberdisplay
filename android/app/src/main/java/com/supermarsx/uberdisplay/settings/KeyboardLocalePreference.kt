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
import com.supermarsx.uberdisplay.input.KeyboardLocale
import com.supermarsx.uberdisplay.input.KeyboardLocaleSet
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

/** The searchable layout list and the wording around the keyboard language. */
object KeyboardLocaleUi {
    /** A layout with its board: "German (ISO)". */
    fun nameWithBoard(context: Context, layout: KeyboardLocale): String =
        context.getString(R.string.kbd_locale_name_board, layout.name, layout.physicalName)

    /** One line saying which layout is in use and why, then the note of an input-method language. */
    fun summary(context: Context, prefs: SharedPreferences?): String {
        val resolved = prefs?.let { KeyboardLocaleSet.current(context, it) } ?: return ""
        val name = nameWithBoard(context, resolved.layout)
        val line = context.getString(
            when (resolved.origin) {
                KeyboardLocaleSet.Origin.CHOSEN -> R.string.kbd_locale_summary_chosen
                KeyboardLocaleSet.Origin.PC -> R.string.kbd_locale_summary_pc
                KeyboardLocaleSet.Origin.DEVICE_LANGUAGE -> R.string.kbd_locale_summary_device
                KeyboardLocaleSet.Origin.DEFAULT -> R.string.kbd_locale_summary_default
            },
            name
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

    private class Row(val value: String, val title: String, val detail: String)

    /** Shows the list with its search box; [onPick] gets `auto` or a layout id. */
    fun show(context: Context, current: String, onPick: (String) -> Unit) {
        val set = KeyboardLocaleSet.get(context)
        val auto = Row(
            KeyboardLocaleSet.AUTO,
            context.getString(R.string.kbd_locale_auto),
            context.getString(R.string.kbd_locale_auto_detail)
        )
        fun rows(query: String): List<Row> {
            val found = set.search(query).map { Row(it.id, it.name, "${it.detail} \u00B7 ${it.physicalName}") }
            return if (query.isBlank()) listOf(auto) + found else found
        }

        val density = context.resources.displayMetrics.density
        val pad = (20 * density).toInt()
        val inflater = LayoutInflater.from(context)
        var shown = rows("")

        val adapter = object : BaseAdapter() {
            override fun getCount() = shown.size
            override fun getItem(position: Int) = shown[position]
            override fun getItemId(position: Int) = position.toLong()
            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val view = (convertView ?: inflater.inflate(R.layout.ud_dialog_item_single, parent, false))
                    as CheckedTextView
                val row = shown[position]
                // Two lines; each keeps its own direction, so right-to-left names read correctly.
                val text = SpannableString(row.title + "\n" + row.detail)
                text.setSpan(
                    RelativeSizeSpan(0.8f), row.title.length + 1, text.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE
                )
                view.maxLines = 3
                view.text = text
                view.isChecked = row.value == current
                return view
            }
        }

        val search = EditText(context).apply {
            setHint(R.string.kbd_locale_search_hint)
            setSingleLine()
            inputType = android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            imeOptions = android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
        }
        val explain = TextView(context).apply {
            setText(R.string.kbd_locale_explain)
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
            addView(search)
            addView(empty)
        }
        val body = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            addView(top)
            addView(list, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        }

        val dialog = MaterialAlertDialogBuilder(context)
            .setTitle(R.string.kbd_locale_title)
            .setView(body)
            .setNegativeButton(android.R.string.cancel, null)
            .create()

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
        val at = shown.indexOfFirst { it.value == current }
        if (at > 0) list.setSelection(at)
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
    }
}
