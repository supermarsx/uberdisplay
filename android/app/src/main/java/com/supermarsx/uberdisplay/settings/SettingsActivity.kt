package com.supermarsx.uberdisplay.settings

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import android.graphics.Typeface
import android.os.Bundle
import android.text.Editable
import android.text.SpannableString
import android.text.Spanned
import android.text.TextWatcher
import android.text.style.ForegroundColorSpan
import android.text.style.StyleSpan
import android.view.KeyEvent
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.fragment.app.Fragment
import androidx.preference.ListPreference
import androidx.preference.Preference
import androidx.preference.PreferenceGroup
import androidx.preference.PreferenceManager
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import androidx.viewpager2.adapter.FragmentStateAdapter
import androidx.viewpager2.widget.ViewPager2
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.chip.Chip
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.tabs.TabLayout
import com.google.android.material.tabs.TabLayoutMediator
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.UberDisplayApp
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.ui.SessionUi

class SettingsActivity : AppCompatActivity() {
    private val tabs = listOf(
        R.string.tab_connection to R.xml.prefs_connection,
        R.string.tab_pcs to R.xml.prefs_pcs,
        R.string.tab_display to R.xml.prefs_display,
        R.string.tab_input to R.xml.prefs_input,
        R.string.tab_pen to R.xml.prefs_pen,
        R.string.tab_advanced to R.xml.prefs_advanced,
        R.string.tab_about to R.xml.prefs_about
    )

    private lateinit var prefs: SharedPreferences
    private lateinit var toolbar: MaterialToolbar
    private lateinit var pager: ViewPager2
    private lateinit var tabLayout: View
    private lateinit var searchBar: View
    private lateinit var searchField: EditText
    private lateinit var searchPanel: View
    private lateinit var searchMessage: TextView
    private lateinit var changedChip: Chip
    private val results = ResultAdapter()

    private var searchOpen = false
    private var index: List<SettingsSearch.Entry> = emptyList()
    private var pendingHighlight: Pair<Int, String>? = null

    private val closeSearchOnBack = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() = closeSearch()
    }

    private val prefListener = SharedPreferences.OnSharedPreferenceChangeListener { _, _ ->
        toolbar.post { refreshChangedCount() }
    }

    private val exportDocument =
        registerForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
            if (uri != null) writeExport(uri)
        }

    private val importDocument =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) readImport(uri)
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_settings)
        com.supermarsx.uberdisplay.ui.Backdrop.install(this, R.drawable.bg_settings)
        prefs = SessionUi.prefs(this)

        toolbar = findViewById(R.id.settingsToolbar)
        tabLayout = findViewById(R.id.settingsTabs)
        searchBar = findViewById(R.id.settingsSearchBar)
        searchField = findViewById(R.id.settingsSearchField)
        searchPanel = findViewById(R.id.settingsSearchPanel)
        searchMessage = findViewById(R.id.settingsSearchMessage)
        changedChip = findViewById(R.id.settingsChangedChip)

        toolbar.setNavigationOnClickListener { if (searchOpen) closeSearch() else finish() }
        toolbar.inflateMenu(R.menu.settings)
        toolbar.setOnMenuItemClickListener { item ->
            when (item.itemId) {
                R.id.settingsSearchAction -> openSearch(changedOnly = false)
                R.id.settingsChangedAction -> openSearch(changedOnly = true)
                R.id.settingsResetTabAction -> currentFragment()?.confirmResetTab()
            }
            true
        }

        pager = findViewById(R.id.settingsContainer)
        pager.adapter = object : FragmentStateAdapter(this) {
            override fun getItemCount(): Int = tabs.size

            override fun createFragment(position: Int): Fragment =
                RootSettingsFragment.newInstance(tabs[position].second)
        }
        // Each tab sits on its own painting.
        pager.registerOnPageChangeCallback(object : ViewPager2.OnPageChangeCallback() {
            override fun onPageSelected(position: Int) {
                com.supermarsx.uberdisplay.ui.Backdrop.show(
                    this@SettingsActivity, TAB_BACKDROPS.getOrElse(position) { R.drawable.bg_settings }
                )
            }
        })
        TabLayoutMediator(tabLayout as TabLayout, pager) { tab, position ->
            tab.setText(tabs[position].first)
        }.attach()

        val list = findViewById<RecyclerView>(R.id.settingsResults)
        list.layoutManager = LinearLayoutManager(this)
        list.adapter = results

        searchField.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                if (searchOpen) runSearch()
            }
        })
        // Enter, from the on-screen or a hardware keyboard, opens the first result.
        searchField.setOnEditorActionListener { _, _, event ->
            if (event == null || event.action == KeyEvent.ACTION_DOWN) {
                results.items.firstOrNull()?.let { open(it) }
            }
            true
        }
        findViewById<View>(R.id.settingsSearchClear).setOnClickListener {
            if (searchField.text.isEmpty()) closeSearch() else searchField.setText("")
        }
        changedChip.setOnCheckedChangeListener { _, _ -> if (searchOpen) runSearch() }
        onBackPressedDispatcher.addCallback(this, closeSearchOnBack)

        if (savedInstanceState == null) {
            val wanted = tabs.indexOfFirst { it.second == intent.getIntExtra(EXTRA_TAB, 0) }
            if (wanted >= 0) pager.setCurrentItem(wanted, false)
        } else if (savedInstanceState.getBoolean(KEY_SEARCH_OPEN)) {
            // The field restores its own text; reopen around it.
            val changedOnly = savedInstanceState.getBoolean(KEY_CHANGED_ONLY)
            toolbar.post { openSearch(changedOnly, keepQuery = true) }
        }
    }

    // A profile pushed by the PC while Settings is open: redraw every row from storage.
    private val profileApplied: (Set<String>) -> Unit = { recreate() }

    override fun onStart() {
        super.onStart()
        prefs.registerOnSharedPreferenceChangeListener(prefListener)
        com.supermarsx.uberdisplay.sync.DeviceSync.addAppliedListener(profileApplied)
        refreshChangedCount()
    }

    override fun onStop() {
        super.onStop()
        prefs.unregisterOnSharedPreferenceChangeListener(prefListener)
        com.supermarsx.uberdisplay.sync.DeviceSync.removeAppliedListener(profileApplied)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putBoolean(KEY_SEARCH_OPEN, searchOpen)
        outState.putBoolean(KEY_CHANGED_ONLY, changedChip.isChecked)
        super.onSaveInstanceState(outState)
    }

    private fun currentFragment(): RootSettingsFragment? =
        supportFragmentManager.findFragmentByTag("f" + pager.currentItem) as? RootSettingsFragment

    // region index

    /**
     * Inflates every tab's preference XML and lists what is in it, so search, the "changed"
     * count and import validation follow the XML without a hand-kept table.
     */
    @SuppressLint("RestrictedApi")
    private fun buildIndex(): List<SettingsSearch.Entry> {
        val manager = PreferenceManager(this)
        val stored = prefs.all
        val entries = ArrayList<SettingsSearch.Entry>()
        for ((titleRes, xml) in tabs) {
            val defaults = SettingsDefaults.load(resources, xml)
            val screen = manager.inflateFromResource(this, xml, null)
            collect(screen, xml, getString(titleRes), "", defaults, stored, entries)
        }
        return entries
    }

    private fun collect(
        group: PreferenceGroup,
        screen: Int,
        tab: String,
        category: String,
        defaults: Map<String, SettingsDefaults.Spec>,
        stored: Map<String, *>,
        out: MutableList<SettingsSearch.Entry>
    ) {
        for (i in 0 until group.preferenceCount) {
            val pref = group.getPreference(i)
            if (pref is PreferenceGroup) {
                collect(pref, screen, tab, pref.title?.toString().orEmpty(), defaults, stored, out)
                continue
            }
            val key = pref.key ?: continue
            val title = pref.title?.toString().orEmpty()
            // A note with no words of its own has nothing to find.
            if (title.isBlank()) continue
            val summary = try {
                pref.summary?.toString().orEmpty()
            } catch (_: RuntimeException) {
                ""
            }
            var extra = (pref as? ListPreference)?.entries?.joinToString(" ").orEmpty()
            if (key == "licenses_open") extra += " " + LibrariesActivity.searchWords(this)
            val spec = defaults[key]
            out.add(
                SettingsSearch.Entry(
                    key, screen, tab, category, title, summary, extra,
                    changed = spec != null && SettingsDefaults.differs(spec, stored[key])
                )
            )
        }
    }

    /** Every value-holding setting across the tabs, with its default. */
    fun allDefaults(): Map<String, SettingsDefaults.Spec> {
        val all = LinkedHashMap<String, SettingsDefaults.Spec>()
        for ((_, xml) in tabs) all.putAll(SettingsDefaults.load(resources, xml))
        return all
    }

    private fun changedCount(): Int {
        val stored = prefs.all
        return allDefaults().values.count { SettingsDefaults.differs(it, stored[it.key]) }
    }

    private fun refreshChangedCount() {
        val count = changedCount()
        val label = getString(R.string.search_changed_count, count)
        toolbar.menu.findItem(R.id.settingsChangedAction)?.apply {
            title = label
            isVisible = count > 0 && !searchOpen
        }
        changedChip.text = label
    }

    // endregion

    // region search

    private fun openSearch(changedOnly: Boolean, keepQuery: Boolean = false) {
        index = buildIndex()
        searchOpen = true
        closeSearchOnBack.isEnabled = true
        changedChip.isChecked = changedOnly
        if (!keepQuery) searchField.setText("")
        toolbar.title = null
        toolbar.menu.findItem(R.id.settingsSearchAction)?.isVisible = false
        toolbar.menu.findItem(R.id.settingsResetTabAction)?.isVisible = false
        searchBar.visibility = View.VISIBLE
        tabLayout.visibility = View.GONE
        pager.visibility = View.INVISIBLE
        searchPanel.visibility = View.VISIBLE
        refreshChangedCount()
        runSearch()
        searchField.requestFocus()
        searchField.setSelection(searchField.text.length)
        // Not when the list is already the answer (the "changed" shortcut).
        if (!changedOnly) {
            searchField.post {
                (getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager)
                    ?.showSoftInput(searchField, InputMethodManager.SHOW_IMPLICIT)
            }
        }
    }

    private fun closeSearch() {
        if (!searchOpen) return
        searchOpen = false
        closeSearchOnBack.isEnabled = false
        (getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager)
            ?.hideSoftInputFromWindow(searchField.windowToken, 0)
        searchField.clearFocus()
        searchBar.visibility = View.GONE
        searchPanel.visibility = View.GONE
        tabLayout.visibility = View.VISIBLE
        pager.visibility = View.VISIBLE
        toolbar.setTitle(R.string.settings_title)
        toolbar.menu.findItem(R.id.settingsSearchAction)?.isVisible = true
        toolbar.menu.findItem(R.id.settingsResetTabAction)?.isVisible = true
        refreshChangedCount()
    }

    private fun runSearch() {
        val query = searchField.text.toString()
        val changedOnly = changedChip.isChecked
        val found = SettingsSearch.search(index, query, changedOnly)
        results.show(found, query)
        val message = when {
            found.isNotEmpty() -> null
            query.isBlank() && changedOnly -> getString(R.string.search_none_changed)
            query.isBlank() -> getString(R.string.search_settings_prompt)
            else -> getString(R.string.search_no_results, query.trim())
        }
        searchMessage.text = message
        searchMessage.visibility = if (message == null) View.GONE else View.VISIBLE
    }

    /** Leaves search and shows the setting on its own tab. */
    private fun open(entry: SettingsSearch.Entry) {
        val tab = tabs.indexOfFirst { it.second == entry.screen }
        if (tab < 0) return
        closeSearch()
        pendingHighlight = entry.screen to entry.key
        pager.setCurrentItem(tab, false)
        // An already-resumed tab will not get onResume again, so ask it directly too.
        pager.post { currentFragment()?.highlightPending() }
    }

    /** Shows the tab made from the preference XML [screen], for a link row on another tab. */
    fun showTab(screen: Int) {
        val tab = tabs.indexOfFirst { it.second == screen }
        if (tab >= 0) pager.setCurrentItem(tab, true)
    }

    /** Hands a tab the setting it should scroll to, once. */
    fun takeHighlight(screen: Int): String? {
        val pending = pendingHighlight ?: return null
        if (pending.first != screen) return null
        pendingHighlight = null
        return pending.second
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.action == KeyEvent.ACTION_DOWN) {
            val typing = currentFocus is EditText
            val find = event.isCtrlPressed && event.keyCode == KeyEvent.KEYCODE_F
            val slash = event.keyCode == KeyEvent.KEYCODE_SLASH && !typing && !event.isCtrlPressed
            if (find || slash) {
                if (searchOpen) searchField.requestFocus() else openSearch(changedOnly = false)
                return true
            }
            if (searchOpen && event.keyCode == KeyEvent.KEYCODE_ESCAPE) {
                closeSearch()
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    private inner class ResultAdapter : RecyclerView.Adapter<ResultAdapter.Holder>() {
        var items: List<SettingsSearch.Entry> = emptyList()
            private set
        private var query = ""

        inner class Holder(view: View) : RecyclerView.ViewHolder(view) {
            val path: TextView = view.findViewById(R.id.resultPath)
            val title: TextView = view.findViewById(R.id.resultTitle)
            val summary: TextView = view.findViewById(R.id.resultSummary)
        }

        @SuppressLint("NotifyDataSetChanged")
        fun show(found: List<SettingsSearch.Entry>, text: String) {
            items = found
            query = text
            notifyDataSetChanged()
        }

        override fun getItemCount(): Int = items.size

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder = Holder(
            LayoutInflater.from(parent.context).inflate(R.layout.item_settings_result, parent, false)
        )

        override fun onBindViewHolder(holder: Holder, position: Int) {
            val entry = items[position]
            holder.path.text = marked(
                if (entry.changed) getString(R.string.search_result_changed, entry.breadcrumb)
                else entry.breadcrumb
            )
            holder.title.text = marked(entry.title)
            holder.summary.text = marked(entry.summary)
            holder.summary.visibility = if (entry.summary.isBlank()) View.GONE else View.VISIBLE
            holder.itemView.setOnClickListener { open(entry) }
        }

        private fun marked(text: String): CharSequence {
            val ranges = SettingsSearch.highlights(text, query)
            if (ranges.isEmpty()) return text
            val accent = ContextCompat.getColor(this@SettingsActivity, R.color.ud_accent)
            val out = SpannableString(text)
            for (range in ranges) {
                out.setSpan(ForegroundColorSpan(accent), range.first, range.last + 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                out.setSpan(StyleSpan(Typeface.BOLD), range.first, range.last + 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            return out
        }
    }

    // endregion

    // region reset, export, import

    /** Applies settings that live outside a screen, then redraws Settings from storage. */
    private fun reloadEverything() {
        UberDisplayApp.applyTheme(this)
        UberDisplayApp.applyRuntimeSettings(prefs)
        AppServices.connectionController.configure(SessionUi.settings(this))
        com.supermarsx.uberdisplay.ui.ListenerLifecycle.evaluate()
        recreate()
    }

    /** "Reset all settings": every tab back to its defaults, after saying how many change. */
    fun confirmResetAll() {
        val stored = prefs.all
        val changed = allDefaults().values.filter { SettingsDefaults.differs(it, stored[it.key]) }
        if (changed.isEmpty()) {
            Toast.makeText(this, R.string.reset_nothing, Toast.LENGTH_SHORT).show()
            return
        }
        MaterialAlertDialogBuilder(this)
            .setTitle(R.string.pref_reset_all)
            .setMessage(
                resources.getQuantityString(R.plurals.reset_all_message, changed.size, changed.size)
            )
            .setPositiveButton(R.string.reset_confirm) { _, _ ->
                val editor = prefs.edit()
                for (spec in changed) editor.remove(spec.key)
                editor.apply()
                Toast.makeText(this, R.string.reset_done, Toast.LENGTH_SHORT).show()
                reloadEverything()
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    fun startExport() {
        exportDocument.launch("uberdisplay-settings.json")
    }

    fun startImport() {
        // Some file pickers label JSON as plain text or as unknown.
        importDocument.launch(arrayOf("application/json", "text/plain", "application/octet-stream"))
    }

    private fun writeExport(uri: android.net.Uri) {
        val device = prefs.getString("device_name", null)?.trim().orEmpty()
            .ifEmpty { android.os.Build.MODEL ?: "" }
        val json = SettingsProfile.toJson(
            SettingsProfile.exportable(prefs.all), MacroRepository(this).load(), device
        )
        val ok = try {
            contentResolver.openOutputStream(uri, "wt")?.use { it.write(json.toByteArray(Charsets.UTF_8)) } != null
        } catch (_: java.io.IOException) {
            false
        } catch (_: RuntimeException) {
            false
        }
        Toast.makeText(this, if (ok) R.string.export_done else R.string.export_failed, Toast.LENGTH_LONG).show()
    }

    private fun readImport(uri: android.net.Uri) {
        val profile = try {
            val text = contentResolver.openInputStream(uri)?.use { input ->
                // A settings file is a few kilobytes; refuse anything absurd.
                val bytes = input.readBytes()
                if (bytes.size > MAX_IMPORT_BYTES) null else String(bytes, Charsets.UTF_8)
            }
            if (text == null) null else SettingsProfile.parse(text)
        } catch (_: SettingsProfile.InvalidProfile) {
            null
        } catch (_: java.io.IOException) {
            null
        } catch (_: RuntimeException) {
            null
        }
        if (profile == null) {
            MaterialAlertDialogBuilder(this)
                .setTitle(R.string.pref_import)
                .setMessage(R.string.import_invalid)
                .setPositiveButton(android.R.string.ok, null)
                .show()
            return
        }
        val repository = MacroRepository(this)
        val schema = allDefaults().mapValues { it.value.type }
        val plan = SettingsProfile.plan(profile.settings, prefs.all, schema, profile.macros, repository.load())
        val lines = mutableListOf(
            resources.getQuantityString(R.plurals.import_changes, plan.changes.size, plan.changes.size)
        )
        if (plan.macros != null) {
            lines += resources.getQuantityString(R.plurals.import_macros, plan.macros.size, plan.macros.size)
        }
        if (plan.skipped.isNotEmpty()) {
            lines += resources.getQuantityString(R.plurals.import_skipped, plan.skipped.size, plan.skipped.size)
        }
        if (profile.device.isNotBlank()) lines += getString(R.string.import_from, profile.device)
        val builder = MaterialAlertDialogBuilder(this)
            .setTitle(R.string.pref_import)
            .setMessage(lines.joinToString("\n\n"))
            .setNegativeButton(android.R.string.cancel, null)
        if (plan.changes.isNotEmpty() || plan.macros != null) {
            builder.setPositiveButton(R.string.import_confirm) { _, _ ->
                SettingsProfile.write(prefs, plan) { repository.save(it) }
                Toast.makeText(this, R.string.import_done, Toast.LENGTH_SHORT).show()
                reloadEverything()
            }
        }
        builder.show()
    }

    // endregion

    companion object {
        /** Optional: the preference XML (for example `R.xml.prefs_pen`) of the tab to open on. */
        const val EXTRA_TAB = "tab"
        private const val KEY_SEARCH_OPEN = "search_open"
        private const val KEY_CHANGED_ONLY = "search_changed_only"
        private const val MAX_IMPORT_BYTES = 1 shl 20
    }
}

private val TAB_BACKDROPS = intArrayOf(
    R.drawable.bg_tab_connection, // Connection
    R.drawable.bg_tab_connection, // PCs: shares the Connection painting until it has its own
    R.drawable.bg_tab_display, // Display
    R.drawable.bg_tab_input, // Input
    R.drawable.bg_tab_pen, // Pen
    R.drawable.bg_tab_advanced, // Advanced
    R.drawable.bg_settings // About
)
