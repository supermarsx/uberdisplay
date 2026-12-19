package com.supermarsx.uberdisplay.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.View
import android.widget.FrameLayout
import android.widget.PopupMenu
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.google.android.material.button.MaterialButton
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.MacroButton
import com.supermarsx.uberdisplay.input.MacroFrame
import com.supermarsx.uberdisplay.input.MacroLocal
import com.supermarsx.uberdisplay.input.MacroPadEdit
import com.supermarsx.uberdisplay.input.MacroPadFormat
import com.supermarsx.uberdisplay.input.MacroPadSettings
import com.supermarsx.uberdisplay.input.MacroPadView
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.sync.DeviceSync
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * The Macro pad screen: the pad ([MacroPadView]) in a frame that can be moved and resized
 * ([MacroPadFrame]), with editing of the tiles, and import and export of the pad as a file.
 */
class MacroDeckActivity : AppCompatActivity(), MacroPadView.Host {
    private lateinit var repository: MacroRepository
    private var buttons: List<MacroButton> = emptyList()
    private lateinit var pad: MacroPadView
    private lateinit var frame: MacroPadFrame
    private lateinit var dot: View
    private lateinit var status: TextView
    private lateinit var editButton: MaterialButton
    private lateinit var layoutButton: MaterialButton
    private lateinit var moreButton: View
    private lateinit var addButton: View

    private val exportFile =
        registerForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
            if (uri != null) writeExport(uri)
        }

    private val importFile =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) readImport(uri)
        }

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
        layoutButton = findViewById(R.id.macroLayout)
        moreButton = findViewById(R.id.macroMore)
        addButton = findViewById(R.id.macroAdd)
        pad = findViewById(R.id.macroPad)
        pad.host = this
        pad.canEdit = true
        pad.applyPrefs()
        pad.setButtons(buttons)
        frame = MacroPadFrame(findViewById<FrameLayout>(R.id.macroArea), pad, MacroFrame.FULL_SCREEN) {
            layoutButton.setText(R.string.macro_layout_edit)
        }
        frame.apply()

        editButton.setOnClickListener { unlocked { setEditing(!pad.editing) } }
        addButton.setOnClickListener { addTile(pad.currentPage(), "") }
        layoutButton.setOnClickListener {
            if (frame.isEditing) {
                frame.hideEditor()
            } else {
                unlocked {
                    setEditing(false)
                    frame.toggleEditor()
                    layoutButton.setText(R.string.frame_done)
                }
            }
        }
        moreButton.setOnClickListener { showMore() }
        SessionUi.bindRotate(this, findViewById(R.id.macroRotate))
        findViewById<View>(R.id.macroClose).setOnClickListener { finish() }
        com.supermarsx.uberdisplay.feedback.KeyFeedback.bindControls(findViewById<View>(R.id.macroClose).parent as? View)
    }

    /** Runs [action] unless the pad is locked; then offers to unlock it. */
    private fun unlocked(action: () -> Unit) {
        if (!pad.settings.locked) {
            action()
            return
        }
        MaterialAlertDialogBuilder(this)
            .setTitle(R.string.macro_locked)
            .setMessage(R.string.macro_locked_body)
            .setPositiveButton(R.string.macro_unlock) { _, _ ->
                SessionUi.prefs(this).edit().putBoolean(MacroPadSettings.KEY_LOCK, false).apply()
                pad.applyPrefs()
                action()
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun setEditing(editing: Boolean) {
        pad.editing = editing
        editButton.setText(if (editing) R.string.frame_done else R.string.macro_edit)
        addButton.visibility = if (editing) View.VISIBLE else View.GONE
    }

    private fun showMore() {
        val menu = PopupMenu(this, moreButton)
        val items = listOf(
            R.string.macro_history_title to { MacroPadUi.showHistory(this, pad) },
            R.string.macro_import to { unlocked { importFile.launch(arrayOf("application/json", "text/*", "application/octet-stream")) } },
            R.string.macro_export to { exportFile.launch(getString(R.string.macro_export_name)) },
            R.string.macro_settings to {
                startActivity(
                    Intent(this, com.supermarsx.uberdisplay.settings.SettingsActivity::class.java)
                        .putExtra(com.supermarsx.uberdisplay.settings.SettingsActivity.EXTRA_TAB, R.xml.prefs_input)
                )
            }
        )
        items.forEachIndexed { index, item -> menu.menu.add(0, index, index, item.first) }
        menu.setOnMenuItemClickListener { chosen ->
            items.getOrNull(chosen.itemId)?.second?.invoke()
            true
        }
        menu.show()
    }

    override fun onUserInteraction() {
        super.onUserInteraction()
        com.supermarsx.uberdisplay.power.BatterySaver.userActive(this)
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
        com.supermarsx.uberdisplay.feedback.KeyFeedback.prepare(this)
        pad.applyPrefs()
        pad.refreshLink()
        frame.apply()
        if (pad.settings.locked && pad.editing) setEditing(false)
    }

    override fun onPause() {
        super.onPause()
        // Nothing stays held on the PC while the pad is not in front.
        pad.releaseAll()
    }

    override fun onStop() {
        super.onStop()
        DeviceSync.removeAppliedListener(profileApplied)
        // A theme change rebuilds this screen; the PC stays connected through it.
        if (!isChangingConfigurations) SessionUi.release(this)
    }

    // A profile pushed by the PC while the pad is open: show the pad it brought.
    private val profileApplied: (Set<String>) -> Unit = { changed ->
        if (com.supermarsx.uberdisplay.sync.SyncedSettings.MACRO_DECK_KEY in changed) {
            buttons = repository.load()
            pad.setButtons(buttons)
        }
        pad.applyPrefs()
        if (Backdrop.affectedBy(changed)) Backdrop.refresh(this)
    }

    private fun render(link: SessionUi.Link) {
        SessionUi.setDot(dot, link)
        status.text = when (link) {
            SessionUi.Link.LINKED -> SessionUi.withHost(this, getString(R.string.macro_ready))
            else -> SessionUi.waitingText(this)
        }
    }

    private fun commit(list: List<MacroButton>) {
        buttons = list
        repository.save(list)
        pad.setButtons(list)
    }

    // region MacroPadView.Host

    override fun localAction(action: String): Boolean {
        when (action) {
            MacroLocal.KEYBOARD -> startActivity(Intent(this, KeyboardActivity::class.java))
            MacroLocal.TOUCHPAD -> startActivity(Intent(this, TouchpadActivity::class.java))
            MacroLocal.MENU -> showMore()
            MacroLocal.ROTATE -> SessionUi.rotate(this)
            MacroLocal.CLOSE -> finish()
            else -> return false
        }
        return true
    }

    override fun editTile(index: Int) {
        val current = buttons.getOrNull(index) ?: return
        if (pad.settings.locked) {
            notice(getString(R.string.macro_locked))
            return
        }
        if (current.isManaged) {
            // Defined on the PC: it is changed there, not here.
            notice(getString(R.string.macro_managed_notice, managedBy()))
            return
        }
        MacroPadUi.editTile(
            this, current, isNew = false, pages = MacroPadEdit.pages(buttons),
            onSave = { updated -> commit(buttons.toMutableList().also { if (index in it.indices) it[index] = updated }) },
            onDelete = { commit(buttons.toMutableList().also { if (index in it.indices) it.removeAt(index) }) }
        )
    }

    override fun addTile(page: String, group: String) {
        if (pad.settings.locked) {
            notice(getString(R.string.macro_locked))
            return
        }
        if (buttons.size >= MacroPadFormat.MAX_BUTTONS) {
            notice(getString(R.string.macro_full))
            return
        }
        MacroPadUi.editTile(
            this, MacroButton("", "", page = page, group = group), isNew = true,
            pages = MacroPadEdit.pages(buttons),
            onSave = { added ->
                // After the last tile of its page and group, so it lands where it was asked for.
                val list = buttons.toMutableList()
                val after = list.indexOfLast { it.page == added.page && it.group == added.group }
                    .takeIf { it >= 0 } ?: list.indexOfLast { it.page == added.page }
                if (after >= 0) list.add(after + 1, added) else list.add(added)
                commit(list)
                pad.showPage(added.page)
            },
            onDelete = null
        )
    }

    override fun moveTile(from: Int, to: Int) {
        val target = buttons.getOrNull(to) ?: return
        if (target.isManaged) {
            // The PC's buttons keep their places.
            notice(getString(R.string.macro_managed_notice, managedBy()))
            return
        }
        commit(MacroPadEdit.move(buttons, from, to))
    }

    override fun notice(text: CharSequence) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show()
    }

    override fun managedBy(): String = MacroPadUi.managedBy(this)

    override fun showHistory() = MacroPadUi.showHistory(this, pad)

    // endregion

    // region import and export

    private fun writeExport(uri: Uri) {
        val ok = try {
            contentResolver.openOutputStream(uri)?.use {
                it.write(MacroPadFormat.writeFile(buttons).toByteArray(Charsets.UTF_8))
                true
            } ?: false
        } catch (_: java.io.IOException) {
            false
        } catch (_: SecurityException) {
            false
        }
        notice(getString(if (ok) R.string.macro_export_done else R.string.macro_export_failed))
    }

    private fun readImport(uri: Uri) {
        val bytes = try {
            contentResolver.openInputStream(uri)?.use { input ->
                // One byte more than allowed is enough to know the file is too large.
                val limit = MacroPadFormat.MAX_IMPORT_BYTES + 1
                val out = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(16 * 1024)
                while (out.size() < limit) {
                    val read = input.read(buffer, 0, minOf(buffer.size, limit - out.size()))
                    if (read < 0) break
                    out.write(buffer, 0, read)
                }
                out.toByteArray()
            }
        } catch (_: java.io.IOException) {
            null
        } catch (_: SecurityException) {
            null
        }
        if (bytes == null) {
            notice(getString(R.string.macro_import_unreadable))
            return
        }
        val result = MacroPadFormat.validateImport(bytes)
        val error = result.error
        if (error != null) {
            MaterialAlertDialogBuilder(this)
                .setTitle(R.string.macro_import)
                .setMessage(
                    when (error) {
                        MacroPadFormat.ImportError.TOO_LARGE -> R.string.macro_import_too_large
                        MacroPadFormat.ImportError.NOT_JSON -> R.string.macro_import_not_json
                        MacroPadFormat.ImportError.NOT_A_PAD -> R.string.macro_import_not_pad
                        MacroPadFormat.ImportError.NO_BUTTONS -> R.string.macro_import_no_buttons
                    }
                )
                .setPositiveButton(android.R.string.ok, null)
                .show()
            return
        }
        val lines = ArrayList<String>()
        lines.add(resources.getQuantityString(R.plurals.import_macros, result.buttons.size, result.buttons.size))
        if (result.dropped > 0) {
            lines.add(resources.getQuantityString(R.plurals.macro_import_dropped, result.dropped, result.dropped))
        }
        if (result.managed > 0) {
            lines.add(resources.getQuantityString(R.plurals.macro_import_managed, result.managed, result.managed))
        }
        MaterialAlertDialogBuilder(this)
            .setTitle(R.string.macro_import)
            .setMessage(lines.joinToString("\n"))
            .setPositiveButton(R.string.macro_import_replace) { _, _ ->
                commit(result.buttons)
                notice(getString(R.string.macro_import_done))
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    // endregion
}
