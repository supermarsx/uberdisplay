package com.supermarsx.uberdisplay.help

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.graphics.Typeface
import android.net.Uri
import android.os.Bundle
import android.text.Editable
import android.text.SpannableString
import android.text.Spanned
import android.text.TextWatcher
import android.text.style.BackgroundColorSpan
import android.text.style.StyleSpan
import android.view.KeyEvent
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.graphics.ColorUtils
import androidx.core.widget.TextViewCompat
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.appbar.MaterialToolbar
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.ui.Backdrop

/**
 * Help: the documentation of the app and of the Windows host, built into the app. A list of
 * topics by section, a search box that filters as you type, and the article. On wide screens
 * list and article sit side by side; otherwise one is shown at a time.
 *
 * Everything comes from `assets/help/help.json`; nothing is fetched. Searches run on the
 * repository's background thread and only the newest answer is shown.
 */
class HelpActivity : AppCompatActivity() {
    private lateinit var searchField: EditText
    private lateinit var searchClear: View
    private lateinit var status: TextView
    private lateinit var list: RecyclerView
    private lateinit var listPane: View
    private lateinit var articleScroll: ScrollView
    private lateinit var article: LinearLayout
    private lateinit var renderer: HelpRenderer
    private val adapter = RowAdapter()

    private var bundle: HelpModel.Bundle? = null
    private var twoPane = false
    private var currentTopic: String? = null
    private var showingArticle = false

    /** Counts searches, so an answer that arrives after a newer question is dropped. */
    private var searchNumber = 0

    private val backToList = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() = showList()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_help)
        Backdrop.install(this, R.drawable.bg_settings)
        findViewById<MaterialToolbar>(R.id.helpToolbar)
            .setNavigationOnClickListener { onBackPressedDispatcher.onBackPressed() }
        searchField = findViewById(R.id.helpSearchField)
        searchClear = findViewById(R.id.helpSearchClear)
        status = findViewById(R.id.helpStatus)
        list = findViewById(R.id.helpList)
        listPane = findViewById(R.id.helpListPane)
        articleScroll = findViewById(R.id.helpArticleScroll)
        article = findViewById(R.id.helpArticle)
        renderer = HelpRenderer(this, ::follow)

        twoPane = resources.getBoolean(R.bool.two_pane)
        if (twoPane) {
            listPane.layoutParams = LinearLayout.LayoutParams(listPaneWidth(), ViewGroup.LayoutParams.MATCH_PARENT)
            findViewById<View>(R.id.helpDivider).visibility = View.VISIBLE
            articleScroll.layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f)
            articleScroll.visibility = View.VISIBLE
        }

        list.layoutManager = LinearLayoutManager(this)
        list.adapter = adapter
        list.itemAnimator = null

        searchField.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                searchClear.visibility = if (s.isNullOrEmpty()) View.INVISIBLE else View.VISIBLE
                refreshList()
            }
        })
        // Enter, from the on-screen or a hardware keyboard, opens the first result.
        searchField.setOnEditorActionListener { _, _, event ->
            if (event == null || event.action == KeyEvent.ACTION_DOWN) {
                adapter.rows.firstOrNull { it is Row.Result }?.let { open(it) }
            }
            true
        }
        searchClear.setOnClickListener { searchField.setText("") }
        onBackPressedDispatcher.addCallback(this, backToList)

        val wantedTopic = savedInstanceState?.getString(KEY_TOPIC) ?: intent.getStringExtra(EXTRA_TOPIC)
        val wantedAnchor = if (savedInstanceState == null) intent.getStringExtra(EXTRA_ANCHOR) else null
        val wasReading = savedInstanceState?.getBoolean(KEY_READING) ?: (wantedTopic != null)
        HelpRepository.load(this) { loaded ->
            if (isFinishing || isDestroyed) return@load
            if (loaded == null) {
                status.setText(R.string.help_load_failed)
                return@load
            }
            bundle = loaded
            refreshList()
            val topic = wantedTopic?.let { loaded.topic(it) }
            when {
                topic != null && (wasReading || twoPane) -> showTopic(topic.id, wantedAnchor)
                twoPane -> loaded.topics.firstOrNull()?.let { showTopic(it.id, null) }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        intent.getStringExtra(EXTRA_TOPIC)?.let { showTopic(it, intent.getStringExtra(EXTRA_ANCHOR)) }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(KEY_TOPIC, currentTopic)
        outState.putBoolean(KEY_READING, showingArticle)
    }

    private fun listPaneWidth(): Int = (LIST_PANE_DP * resources.displayMetrics.density).toInt()

    // region list and search

    /** The topic list, or the results for what is typed. */
    private fun refreshList() {
        val loaded = bundle ?: return
        val query = searchField.text.toString()
        val number = ++searchNumber
        if (query.isBlank()) {
            status.visibility = View.GONE
            val rows = ArrayList<Row>()
            for (section in loaded.sections) {
                rows.add(Row.Section(section))
                loaded.topics.filter { it.section == section }.mapTo(rows) { Row.Topic(it) }
            }
            adapter.show(rows)
            return
        }
        HelpRepository.worker.execute {
            val result = HelpSearch.search(loaded.index, query)
            val rows = result.hits.map { hit ->
                Row.Result(
                    loaded.topics[hit.topic],
                    hit,
                    HelpSearch.snippet(loaded.index.entries[hit.entry].text, result.marks)
                )
            }
            runOnUiThread {
                // Only the answer to what is in the box now.
                if (number != searchNumber || isDestroyed) return@runOnUiThread
                status.visibility = View.VISIBLE
                status.text = if (rows.isEmpty()) {
                    getString(R.string.help_no_results, query.trim())
                } else {
                    resources.getQuantityString(R.plurals.help_results, rows.size, rows.size)
                }
                adapter.show(rows)
                list.scrollToPosition(0)
            }
        }
    }

    private fun open(row: Row) {
        when (row) {
            is Row.Topic -> showTopic(row.topic.id, null)
            is Row.Result -> showTopic(row.topic.id, row.hit.anchor.ifEmpty { null })
            is Row.Section -> Unit
        }
    }

    // endregion

    // region article

    private fun showTopic(id: String, anchor: String?) {
        val topic = bundle?.topic(id) ?: return
        currentTopic = topic.id
        showingArticle = true
        adapter.selected = if (twoPane) topic.id else null
        if (!twoPane) {
            listPane.visibility = View.GONE
            articleScroll.visibility = View.VISIBLE
            backToList.isEnabled = true
            hideKeyboard()
        }
        val pane = resources.displayMetrics.widthPixels - if (twoPane) listPaneWidth() else 0
        val width = pane - 2 * resources.getDimensionPixelSize(R.dimen.page_padding)
        val anchors = renderer.render(article, topic, width)
        article.alpha = 0f
        article.animate().alpha(1f).setDuration(if (animationsOn()) FADE_MS else 0L).start()
        val target = anchor?.let { anchors[it] }
        articleScroll.post {
            val offset = (8 * resources.displayMetrics.density).toInt()
            articleScroll.scrollTo(0, if (target != null) target.top - offset else 0)
        }
    }

    private fun showList() {
        showingArticle = false
        backToList.isEnabled = false
        articleScroll.visibility = View.GONE
        listPane.visibility = View.VISIBLE
    }

    /** The system's "remove animations" setting switches the fade off. */
    private fun animationsOn(): Boolean = try {
        android.provider.Settings.Global.getFloat(
            contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f
        ) > 0f
    } catch (_: RuntimeException) {
        true
    }

    private fun hideKeyboard() {
        val manager = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
        manager?.hideSoftInputFromWindow(searchField.windowToken, 0)
        searchField.clearFocus()
    }

    /** A link in an article was tapped. */
    private fun follow(target: String) {
        when {
            target.startsWith("topic:") -> {
                val id = target.substring(6).substringBefore('#')
                showTopic(id, target.substringAfter('#', "").ifEmpty { null })
            }
            target.startsWith("android:") -> openScreen(target.substring(8))
            target.startsWith("https://") -> try {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(target)))
            } catch (_: ActivityNotFoundException) {
                Toast.makeText(this, R.string.help_no_browser, Toast.LENGTH_SHORT).show()
            }
        }
    }

    /** Opens a Settings tab or a screen of the app named by an `android:` link. */
    private fun openScreen(target: String) {
        val intent = Intent()
        val tab = HelpLinks.settingsTabs[target]
        val screen = HelpLinks.screens[target]
        when {
            tab != null -> {
                intent.setClassName(this, HelpLinks.SETTINGS_CLASS)
                // SettingsActivity.EXTRA_TAB: the preference XML of the tab to open on.
                intent.putExtra(HelpLinks.SETTINGS_TAB_EXTRA, resources.getIdentifier(tab, "xml", packageName))
            }
            screen != null -> intent.setClassName(this, screen)
            else -> {
                Toast.makeText(this, R.string.help_link_unavailable, Toast.LENGTH_SHORT).show()
                return
            }
        }
        try {
            startActivity(intent)
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, R.string.help_link_unavailable, Toast.LENGTH_SHORT).show()
        }
    }

    // endregion

    // region rows

    private sealed class Row {
        data class Section(val name: String) : Row()
        data class Topic(val topic: HelpModel.Topic) : Row()
        data class Result(
            val topic: HelpModel.Topic,
            val hit: HelpSearch.Hit,
            val snippet: HelpSearch.Snippet
        ) : Row()
    }

    private class Holder(view: View) : RecyclerView.ViewHolder(view)

    private inner class RowAdapter : RecyclerView.Adapter<Holder>() {
        var rows: List<Row> = emptyList()
            private set

        /** The topic shown beside the list in the two-pane layout. */
        var selected: String? = null
            set(value) {
                if (field == value) return
                field = value
                notifyDataSetChanged()
            }

        fun show(next: List<Row>) {
            rows = next
            notifyDataSetChanged()
        }

        override fun getItemCount(): Int = rows.size

        override fun getItemViewType(position: Int): Int = when (rows[position]) {
            is Row.Section -> TYPE_SECTION
            is Row.Topic -> TYPE_TOPIC
            is Row.Result -> TYPE_RESULT
        }

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
            val pad = resources.getDimensionPixelSize(R.dimen.page_padding)
            val density = resources.displayMetrics.density
            val view: View = when (viewType) {
                TYPE_RESULT -> LayoutInflater.from(parent.context).inflate(R.layout.item_help_result, parent, false)
                TYPE_SECTION -> TextView(parent.context).apply {
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
                    setPadding(pad, (20 * density).toInt(), pad, (4 * density).toInt())
                    androidx.core.view.ViewCompat.setAccessibilityHeading(this, true)
                }
                else -> TextView(parent.context).apply {
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Subtitle)
                    minHeight = (48 * density).toInt()
                    gravity = android.view.Gravity.CENTER_VERTICAL
                    setPadding(pad, (8 * density).toInt(), pad, (8 * density).toInt())
                    isClickable = true
                    isFocusable = true
                }
            }
            view.layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
            )
            return Holder(view)
        }

        override fun onBindViewHolder(holder: Holder, position: Int) {
            val view = holder.itemView
            when (val row = rows[position]) {
                is Row.Section -> (view as TextView).text = row.name
                is Row.Topic -> {
                    (view as TextView).text = row.topic.title
                    val chosen = row.topic.id == selected
                    view.isSelected = chosen
                    // A plate behind the open topic; the ripple otherwise.
                    if (chosen) {
                        view.setBackgroundColor(ContextCompat.getColor(view.context, R.color.ud_raised))
                    } else {
                        val ripple = android.util.TypedValue()
                        view.context.theme.resolveAttribute(android.R.attr.selectableItemBackground, ripple, true)
                        view.setBackgroundResource(ripple.resourceId)
                    }
                    view.setOnClickListener { open(row) }
                }
                is Row.Result -> {
                    view.findViewById<TextView>(R.id.helpResultSection).text = row.topic.section
                    view.findViewById<TextView>(R.id.helpResultTitle).text = if (row.hit.heading.isEmpty()) {
                        row.topic.title
                    } else {
                        getString(R.string.help_result_title, row.topic.title, row.hit.heading)
                    }
                    view.findViewById<TextView>(R.id.helpResultText).text = marked(row.snippet)
                    view.setOnClickListener { open(row) }
                }
            }
        }
    }

    /** A snippet with its matches in bold on a gold wash, so colour is not the only signal. */
    private fun marked(snippet: HelpSearch.Snippet): CharSequence {
        val out = SpannableString(snippet.text)
        val wash = ColorUtils.setAlphaComponent(ContextCompat.getColor(this, R.color.ud_gold), 70)
        for (range in snippet.ranges) {
            out.setSpan(BackgroundColorSpan(wash), range.first, range.last + 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            out.setSpan(StyleSpan(Typeface.BOLD), range.first, range.last + 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        return out
    }

    // endregion

    companion object {
        /** Optional: the id of the topic to open, for example `usb-overview`. */
        const val EXTRA_TOPIC = "topic"

        /** Optional, with [EXTRA_TOPIC]: the heading to scroll to. */
        const val EXTRA_ANCHOR = "anchor"
        private const val KEY_TOPIC = "help_topic"
        private const val KEY_READING = "help_reading"
        private const val LIST_PANE_DP = 360
        private const val FADE_MS = 160L
        private const val TYPE_SECTION = 0
        private const val TYPE_TOPIC = 1
        private const val TYPE_RESULT = 2

        fun intent(context: Context, topic: String? = null, anchor: String? = null): Intent =
            Intent(context, HelpActivity::class.java).apply {
                if (topic != null) putExtra(EXTRA_TOPIC, topic)
                if (anchor != null) putExtra(EXTRA_ANCHOR, anchor)
            }

        /** Opens Help, on [topic] and [anchor] when given. Works from any context. */
        fun open(context: Context, topic: String? = null, anchor: String? = null) {
            val intent = intent(context, topic, anchor)
            // A view's context is often a wrapper around the activity.
            var owner: Context? = context
            while (owner is android.content.ContextWrapper && owner !is android.app.Activity) owner = owner.baseContext
            if (owner !is android.app.Activity) intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(intent)
        }
    }
}
