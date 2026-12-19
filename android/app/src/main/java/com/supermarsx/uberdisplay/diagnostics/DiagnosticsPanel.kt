package com.supermarsx.uberdisplay.diagnostics

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.core.content.ContextCompat
import androidx.core.widget.TextViewCompat
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.materialswitch.MaterialSwitch
import com.supermarsx.uberdisplay.R

/**
 * The diagnostics screen itself, on the views of `activity_diagnostics.xml`: the sections,
 * refreshed about once a second between [start] and [stop], the "include addresses and ids"
 * switch, and the copy and share buttons. The same panel is shown as its own screen from
 * Settings and as a dialog over a running session.
 *
 * Everything is read on a background thread; only the finished text reaches the main thread.
 */
class DiagnosticsPanel(private val root: View, onClose: () -> Unit) {
    private val context: Context = root.context
    private val main = Handler(Looper.getMainLooper())
    private val collector = DiagnosticsCollector(context)

    private val sectionsView: LinearLayout = root.findViewById(R.id.diagnosticsSections)
    private val includeSwitch: MaterialSwitch = root.findViewById(R.id.diagnosticsIncludeIds)
    private val includeHint: TextView = root.findViewById(R.id.diagnosticsIncludeIdsHint)
    private val bodies = ArrayList<TextView>()

    private var worker: HandlerThread? = null
    private var work: Handler? = null

    /** Bumped by [stop], so a result that comes back late is dropped. */
    private var run = 0

    @Volatile
    private var includeIds = false

    // Worker thread only: the placeholder table, kept so numbers stay put across refreshes.
    private var redactor: Redactor? = null
    private var redactorKey: Pair<String, String>? = null

    private val tick = object : Runnable {
        override fun run() {
            refresh()
            main.postDelayed(this, REFRESH_MS)
        }
    }

    init {
        root.findViewById<MaterialToolbar>(R.id.diagnosticsToolbar).setNavigationOnClickListener { onClose() }
        includeSwitch.setOnCheckedChangeListener { _, checked ->
            includeIds = checked
            includeHint.setText(
                if (checked) R.string.diagnostics_include_ids_on else R.string.diagnostics_include_ids_off
            )
            refresh()
        }
        root.findViewById<View>(R.id.diagnosticsCopy).setOnClickListener { withReport(::copy) }
        root.findViewById<View>(R.id.diagnosticsShare).setOnClickListener { withReport(::share) }
        root.findViewById<View>(R.id.diagnosticsScreenTest)?.setOnClickListener {
            context.startActivity(
                Intent(context, com.supermarsx.uberdisplay.screentest.ScreenTestActivity::class.java)
            )
        }
    }

    /** Whether addresses and ids are shown; kept by the host across a rotation. */
    var includeAddresses: Boolean
        get() = includeIds
        set(value) {
            includeSwitch.isChecked = value
        }

    fun start() {
        if (worker != null) return
        val thread = HandlerThread("diagnostics-collect").also { it.start() }
        worker = thread
        work = Handler(thread.looper)
        main.removeCallbacks(tick)
        tick.run()
    }

    fun stop() {
        run++
        main.removeCallbacks(tick)
        work?.removeCallbacksAndMessages(null)
        worker?.quitSafely()
        worker = null
        work = null
    }

    private fun redactorFor(app: DiagnosticsReport.App): Redactor? {
        if (includeIds) return null
        val key = app.deviceName to app.deviceId
        val current = redactor
        if (current != null && redactorKey == key) return current
        return DiagnosticsReport.redactorFor(app).also {
            redactor = it
            redactorKey = key
        }
    }

    private fun refresh() {
        val handler = work ?: return
        val mine = run
        // One at a time: a slow read is not queued up behind itself.
        handler.removeCallbacksAndMessages(REFRESH_TOKEN)
        handler.postAtTime({
            val sections = try {
                val snapshot = collector.collect()
                DiagnosticsReport.sections(snapshot, redactorFor(snapshot.app), newestFirst = true)
            } catch (e: RuntimeException) {
                listOf(DiagnosticsReport.Section("Diagnostics", listOf("Could not read the device: $e")))
            }
            main.post { if (mine == run) show(sections) }
        }, REFRESH_TOKEN, android.os.SystemClock.uptimeMillis())
    }

    /** Builds the report from a fresh reading, then hands it over on the main thread. */
    private fun withReport(use: (String) -> Unit) {
        val handler = work ?: return
        val mine = run
        handler.post {
            val text = try {
                val snapshot = collector.collect()
                DiagnosticsReport.text(snapshot, redactorFor(snapshot.app))
            } catch (e: RuntimeException) {
                "UberDisplay diagnostics report\nCould not read the device: $e\n"
            }
            main.post { if (mine == run) use(text) }
        }
    }

    private fun show(sections: List<DiagnosticsReport.Section>) {
        if (bodies.size != sections.size) {
            sectionsView.removeAllViews()
            bodies.clear()
            for (section in sections) {
                sectionsView.addView(title(section.title))
                bodies.add(body().also { sectionsView.addView(it) })
            }
        }
        for ((index, section) in sections.withIndex()) {
            val view = bodies[index]
            val text = section.text
            // Unchanged text is left alone, so a selection in it survives the refresh.
            if (view.text.toString() != text) view.text = text
        }
    }

    private fun title(text: String): TextView = TextView(context).apply {
        TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
        this.text = text
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
        ).apply { topMargin = dp(24) }
    }

    private fun body(): TextView = TextView(context).apply {
        TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
        setTextColor(ContextCompat.getColor(context, R.color.ud_text))
        textSize = 13f
        setTextIsSelectable(true)
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
        ).apply { topMargin = dp(6) }
    }

    private fun dp(value: Int): Int = (value * context.resources.displayMetrics.density).toInt()

    private fun copy(report: String) {
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
        clipboard.setPrimaryClip(
            ClipData.newPlainText(context.getString(R.string.diagnostics_share_subject), report)
        )
        Toast.makeText(context, R.string.diagnostics_copied, Toast.LENGTH_SHORT).show()
    }

    private fun share(report: String) {
        val send = Intent(Intent.ACTION_SEND)
            .setType("text/plain")
            .putExtra(Intent.EXTRA_SUBJECT, context.getString(R.string.diagnostics_share_subject))
            .putExtra(Intent.EXTRA_TEXT, report)
        try {
            context.startActivity(Intent.createChooser(send, context.getString(R.string.diagnostics_share)))
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(context, R.string.diagnostics_share_failed, Toast.LENGTH_LONG).show()
        }
    }

    private companion object {
        const val REFRESH_MS = 1_000L
        val REFRESH_TOKEN = Any()
    }
}
