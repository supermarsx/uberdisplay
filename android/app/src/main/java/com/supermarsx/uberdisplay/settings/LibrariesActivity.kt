package com.supermarsx.uberdisplay.settings

import android.content.Context
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.appbar.MaterialToolbar
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.ui.Backdrop
import org.json.JSONException
import org.json.JSONObject
import java.io.IOException

/**
 * Everything third-party that ships in the app, with its licence. The list is
 * `assets/about/libraries.json`, written by `android/tools/gen_libraries.py`; licence
 * texts are stored once under `assets/licenses/`.
 */
class LibrariesActivity : AppCompatActivity() {
    /** A header when [header] is set; otherwise one component. [text] is an asset path. */
    private class Row(
        val header: String? = null,
        val title: String = "",
        val detail: String = "",
        val license: String = "",
        val text: String = ""
    )

    private lateinit var toolbar: MaterialToolbar
    private lateinit var list: RecyclerView
    private lateinit var textScroll: View
    private lateinit var textView: TextView
    private var shownText: String? = null
    private var shownTitle: String? = null

    private val closeText = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() = showList()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_libraries)
        Backdrop.install(this, R.drawable.bg_settings)
        toolbar = findViewById(R.id.librariesToolbar)
        list = findViewById(R.id.librariesList)
        textScroll = findViewById(R.id.librariesTextScroll)
        textView = findViewById(R.id.librariesText)
        toolbar.setNavigationOnClickListener { onBackPressedDispatcher.onBackPressed() }
        onBackPressedDispatcher.addCallback(this, closeText)

        list.layoutManager = LinearLayoutManager(this)
        list.adapter = Adapter(rows())

        val direct = intent.getStringExtra(EXTRA_SHOW_TEXT)
        val restored = savedInstanceState?.getString(KEY_TEXT)
        when {
            // Opened for one document (the project licence): Back leaves the screen.
            direct != null -> {
                showText(direct, intent.getStringExtra(EXTRA_TITLE) ?: getString(R.string.pref_licenses))
                closeText.isEnabled = false
            }
            restored != null -> showText(restored, savedInstanceState.getString(KEY_TITLE).orEmpty())
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString(KEY_TEXT, shownText)
        outState.putString(KEY_TITLE, shownTitle)
        super.onSaveInstanceState(outState)
    }

    private fun showText(asset: String, title: String) {
        val text = readAsset(this, asset) ?: return
        shownText = asset
        shownTitle = title
        textView.text = text
        textScroll.scrollTo(0, 0)
        textScroll.visibility = View.VISIBLE
        list.visibility = View.GONE
        toolbar.title = title
        closeText.isEnabled = true
    }

    private fun showList() {
        shownText = null
        shownTitle = null
        textScroll.visibility = View.GONE
        list.visibility = View.VISIBLE
        toolbar.setTitle(R.string.pref_licenses)
        closeText.isEnabled = false
    }

    private fun rows(): List<Row> {
        val rows = ArrayList<Row>()
        val root = try {
            JSONObject(readAsset(this, DATA) ?: return rows)
        } catch (_: JSONException) {
            return rows
        }

        fun components(name: String, header: Int) {
            val items = root.optJSONArray(name) ?: return
            if (items.length() == 0) return
            rows.add(Row(header = getString(header)))
            for (i in 0 until items.length()) {
                val item = items.optJSONObject(i) ?: continue
                val version = item.optString("version")
                rows.add(
                    Row(
                        title = item.optString("name") + if (version.isEmpty()) "" else " $version",
                        detail = item.optString("id"),
                        license = item.optString("license"),
                        text = item.optString("text")
                    )
                )
            }
        }

        root.optJSONObject("app")?.let { app ->
            rows.add(Row(header = getString(R.string.libraries_group_app)))
            rows.add(
                Row(
                    title = app.optString("name") + " " + app.optString("version"),
                    license = app.optString("license"),
                    text = app.optString("text")
                )
            )
        }
        components("libraries", R.string.libraries_group_libraries)
        components("bundled", R.string.libraries_group_bundled)
        components("fonts", R.string.libraries_group_fonts)

        root.optJSONObject("artwork")?.let { art ->
            val works = art.optJSONArray("works") ?: return@let
            rows.add(Row(header = getString(R.string.libraries_group_artwork)))
            for (i in 0 until works.length()) {
                val work = works.optJSONObject(i) ?: continue
                rows.add(
                    Row(
                        title = work.optString("title"),
                        detail = work.optString("artist") + ", " + work.optString("date"),
                        license = getString(R.string.libraries_public_domain)
                    )
                )
            }
            val note = art.optString("note")
            if (note.isNotEmpty()) rows.add(Row(detail = note))
        }

        // Only when the host's own list was bundled by the generator.
        if (assetExists(this, HOST)) {
            rows.add(Row(header = getString(R.string.libraries_group_host)))
            rows.add(
                Row(
                    title = getString(R.string.libraries_host_title),
                    detail = getString(R.string.libraries_host_detail),
                    text = HOST
                )
            )
        }
        return rows
    }

    private inner class Adapter(val rows: List<Row>) : RecyclerView.Adapter<Adapter.Holder>() {
        inner class Holder(view: View) : RecyclerView.ViewHolder(view) {
            val path: TextView = view.findViewById(R.id.resultPath)
            val title: TextView = view.findViewById(R.id.resultTitle)
            val summary: TextView = view.findViewById(R.id.resultSummary)
        }

        override fun getItemCount(): Int = rows.size

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder = Holder(
            LayoutInflater.from(parent.context).inflate(R.layout.item_settings_result, parent, false)
        )

        override fun onBindViewHolder(holder: Holder, position: Int) {
            val row = rows[position]
            fun set(view: TextView, text: String) {
                view.text = text
                view.visibility = if (text.isEmpty()) View.GONE else View.VISIBLE
            }
            set(holder.path, row.header.orEmpty())
            set(holder.title, row.title)
            set(
                holder.summary,
                listOf(row.license, row.detail).filter { it.isNotEmpty() }.joinToString("\n")
            )
            val opens = row.text.isNotEmpty()
            holder.itemView.isClickable = opens
            holder.itemView.isFocusable = opens
            if (opens) {
                holder.itemView.setOnClickListener { showText(row.text, row.title) }
            } else {
                holder.itemView.setOnClickListener(null)
                holder.itemView.isClickable = false
            }
        }
    }

    companion object {
        /** Asset path of one text to show instead of the list. */
        const val EXTRA_SHOW_TEXT = "show_text"
        const val EXTRA_TITLE = "title"
        private const val KEY_TEXT = "text"
        private const val KEY_TITLE = "title"
        private const val DATA = "about/libraries.json"
        private const val HOST = "about/host_third_party.md"

        private fun readAsset(context: Context, path: String): String? = try {
            context.assets.open(path).use { it.readBytes().toString(Charsets.UTF_8) }
        } catch (_: IOException) {
            null
        }

        private fun assetExists(context: Context, path: String): Boolean = try {
            context.assets.open(path).close()
            true
        } catch (_: IOException) {
            false
        }

        /** Asset path of the Windows host's own third-party list, for [EXTRA_SHOW_TEXT]. */
        const val HOST_LIST = HOST

        class Work(val title: String, val artist: String, val date: String)

        /** The fonts (name to licence) and paintings that ship in the app, for the About tab. */
        class Credits(
            val fonts: List<Pair<String, String>>,
            val works: List<Work>,
            val note: String,
            val hostListBundled: Boolean
        )

        /** Null when the generated list is missing or unreadable. */
        fun credits(context: Context): Credits? {
            val root = try {
                JSONObject(readAsset(context, DATA) ?: return null)
            } catch (_: JSONException) {
                return null
            }
            val fonts = ArrayList<Pair<String, String>>()
            root.optJSONArray("fonts")?.let { items ->
                for (i in 0 until items.length()) {
                    val item = items.optJSONObject(i) ?: continue
                    fonts.add(item.optString("name") to item.optString("license"))
                }
            }
            val works = ArrayList<Work>()
            val art = root.optJSONObject("artwork")
            art?.optJSONArray("works")?.let { items ->
                for (i in 0 until items.length()) {
                    val item = items.optJSONObject(i) ?: continue
                    works.add(Work(item.optString("title"), item.optString("artist"), item.optString("date")))
                }
            }
            return Credits(fonts, works, art?.optString("note").orEmpty(), assetExists(context, HOST))
        }

        /** Component names, so settings search finds "Inter" or "Material" on the row. */
        fun searchWords(context: Context): String {
            val root = try {
                JSONObject(readAsset(context, DATA) ?: return "")
            } catch (_: JSONException) {
                return ""
            }
            val words = LinkedHashSet<String>()
            for (group in listOf("libraries", "bundled", "fonts")) {
                val items = root.optJSONArray(group) ?: continue
                for (i in 0 until items.length()) {
                    val item = items.optJSONObject(i) ?: continue
                    words.add(item.optString("name"))
                    words.add(item.optString("license"))
                }
            }
            root.optJSONObject("artwork")?.optJSONArray("works")?.let { works ->
                for (i in 0 until works.length()) {
                    val work = works.optJSONObject(i) ?: continue
                    words.add(work.optString("title"))
                    words.add(work.optString("artist"))
                }
            }
            return words.joinToString(" ")
        }
    }
}
