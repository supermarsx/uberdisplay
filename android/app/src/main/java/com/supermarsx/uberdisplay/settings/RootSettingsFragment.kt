package com.supermarsx.uberdisplay.settings

import android.os.Bundle
import android.view.View
import android.widget.TextView
import androidx.preference.EditTextPreference
import androidx.preference.ListPreference
import androidx.preference.Preference
import androidx.preference.PreferenceCategory
import androidx.preference.PreferenceGroup
import androidx.preference.PreferenceScreen
import androidx.preference.PreferenceViewHolder
import androidx.preference.SeekBarPreference
import androidx.preference.TwoStatePreference
import androidx.recyclerview.widget.RecyclerView
import androidx.preference.PreferenceFragmentCompat
import androidx.preference.SwitchPreferenceCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.RootModuleStatus
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.sonarpen.SonarPenCalibrationActivity
import com.supermarsx.uberdisplay.sonarpen.SonarPenStatus
import android.content.Intent
import com.supermarsx.uberdisplay.transport.TransportStatus
import com.supermarsx.uberdisplay.protocol.ProtocolConstants
import com.supermarsx.uberdisplay.transport.ConnectionSettings
import com.supermarsx.uberdisplay.transport.HostRegistry
import com.supermarsx.uberdisplay.transport.KnownHosts
import com.supermarsx.uberdisplay.sync.DeviceSync
import com.supermarsx.uberdisplay.ui.SessionUi
import com.supermarsx.uberdisplay.actionmenu.ActionMenuRepository
import com.supermarsx.uberdisplay.actionmenu.ActionMenuSender

class RootSettingsFragment : PreferenceFragmentCompat() {
    override fun onCreatePreferences(savedInstanceState: Bundle?, rootKey: String?) {
        val screen = requireArguments().getInt(ARG_SCREEN)
        // Before the rows exist: a list row stores its default the moment it is created.
        GesturePrefs.migrate(preferenceManager.sharedPreferences)
        setPreferencesFromResource(screen, rootKey)
        // Each tab holds a subset of the preferences; every hook below skips what is absent.
        wireSonarPenPreferences()
        wireDiagnosticsPreferences()
        wireTransportReset()
        wireActionMenuConfig()
        wireAbout()
        wireAppearance()
        wireMacros()
        wireConnection()
        wireSync()
        wirePenTest()
        PenButtonPrefs.wire(this)
        PicturePrefs.wire(this)
        TouchFeedbackPrefs.wire(this)
        GesturePrefs.wire(this)
        KeyFeedbackPrefs.wire(this)
        MacroPadPrefs.wire(this)
        TouchpadLayoutPrefs.wire(this)
        DeckPrefs.wire(this)
        PcsPrefs.wire(this)
        KeyboardLocaleUi.wire(this)
        wireLicenses()
        updateTransportStatus()
    }

    private fun toast(message: Int) {
        android.widget.Toast.makeText(requireContext(), message, android.widget.Toast.LENGTH_SHORT).show()
    }

    // region connection

    private fun wireConnection() {
        val context = requireContext()
        findPreference<EditTextPreference>("connection_port")?.apply {
            setOnBindEditTextListener { field ->
                field.inputType = android.text.InputType.TYPE_CLASS_NUMBER
                field.setSelection(field.text.length)
            }
            summaryProvider = Preference.SummaryProvider<EditTextPreference> { pref ->
                getString(
                    R.string.pref_conn_port_summary,
                    ConnectionSettings.parsePort(pref.text) ?: ProtocolConstants.DEFAULT_TCP_PORT
                )
            }
            setOnPreferenceChangeListener { _, value ->
                val ok = ConnectionSettings.parsePort(value as? String) != null
                if (ok) view?.post { applyConnection() } else toast(R.string.pref_conn_port_invalid)
                ok
            }
        }
        findPreference<EditTextPreference>("connection_single_host")?.apply {
            setOnBindEditTextListener { field ->
                field.inputType = android.text.InputType.TYPE_CLASS_PHONE
                field.setSelection(field.text.length)
            }
            summaryProvider = Preference.SummaryProvider<EditTextPreference> { pref ->
                pref.text?.trim().orEmpty().ifEmpty { getString(R.string.pref_conn_single_host_unset) }
            }
            setOnPreferenceChangeListener { _, value ->
                val text = (value as? String).orEmpty().trim()
                val ok = text.isEmpty() || ConnectionSettings.isIpv4(text)
                if (ok) view?.post { applyConnection() } else toast(R.string.pref_conn_single_host_invalid)
                ok
            }
        }
        val live = listOf(
            "connection_allow", "connection_network", "connection_mode", "connection_usb_mode", "connection_no_delay",
            "connection_keep_alive", "connection_send_poll", "connection_idle_timeout"
        )
        for (key in live) {
            findPreference<Preference>(key)?.setOnPreferenceChangeListener { _, _ ->
                view?.post { applyConnection() }
                true
            }
        }
        findPreference<Preference>("connection_approved_manage")?.setOnPreferenceClickListener {
            manageApprovedHosts()
            true
        }
        findPreference<Preference>("connection_auto_listen")?.setOnPreferenceChangeListener { _, value ->
            // Nothing else is holding the listener open while Settings is in front.
            view?.post {
                com.supermarsx.uberdisplay.ui.ListenerLifecycle.evaluate()
                updateTransportStatus()
            }
            true
        }
        findPreference<Preference>("connection_restart")?.setOnPreferenceClickListener {
            toast(
                if (SessionUi.restart(context)) R.string.pref_conn_restart_done
                else R.string.pref_conn_restart_idle
            )
            updateTransportStatus()
            // The listener thread reports its state a moment later.
            view?.postDelayed({ if (isAdded) updateTransportStatus() }, 600)
            true
        }
        findPreference<Preference>("usb_tether_settings")?.setOnPreferenceClickListener {
            if (!com.supermarsx.uberdisplay.transport.UsbTether.openSettings(context)) {
                android.widget.Toast.makeText(context, R.string.usb_tether_no_settings, android.widget.Toast.LENGTH_LONG).show()
            }
            true
        }
        findPreference<Preference>("usb_tether_root_on")?.setOnPreferenceClickListener {
            Thread {
                val failure = com.supermarsx.uberdisplay.transport.RootTether.request(true)
                activity?.runOnUiThread {
                    if (!isAdded) return@runOnUiThread
                    android.widget.Toast.makeText(
                        context,
                        if (failure == null) getString(R.string.tether_root_done)
                        else getString(R.string.tether_root_failed, failure),
                        android.widget.Toast.LENGTH_LONG
                    ).show()
                    view?.postDelayed({ if (isAdded) updateAddress() }, 1500)
                }
            }.start()
            true
        }
        findPreference<Preference>("usb_accessory_connect")?.setOnPreferenceClickListener {
            // Connecting needs the listener; a session screen normally starts it.
            SessionUi.ensureStarted(context)
            com.supermarsx.uberdisplay.transport.AccessoryLink.connectFromUser()
            view?.postDelayed({ if (isAdded) updateAddress() }, 600)
            true
        }
        findPreference<Preference>("usb_developer_options")?.setOnPreferenceClickListener {
            if (!com.supermarsx.uberdisplay.ui.UsbCheck.openDeveloperOptions(context)) {
                android.widget.Toast.makeText(context, R.string.usb_developer_hint, android.widget.Toast.LENGTH_LONG).show()
            }
            true
        }
        findPreference<EditTextPreference>("device_name")?.apply {
            summaryProvider = Preference.SummaryProvider<EditTextPreference> { pref ->
                pref.text?.trim().orEmpty().ifEmpty { android.os.Build.MODEL ?: "" }
            }
            setOnBindEditTextListener { field ->
                if (field.text.isEmpty()) field.hint = android.os.Build.MODEL
                field.setSelection(field.text.length)
            }
        }
        updateConnectionDependents()
    }

    // region sync and known PCs

    private fun wireSync() {
        findPreference<Preference>("profile_sync_now")?.setOnPreferenceClickListener {
            toast(
                when (DeviceSync.syncNow()) {
                    null -> R.string.sync_now_started
                    DeviceSync.Refusal.OFF -> R.string.sync_now_off
                    DeviceSync.Refusal.NOT_CONNECTED -> R.string.sync_now_offline
                    DeviceSync.Refusal.HOST_UNSUPPORTED -> R.string.sync_now_unsupported
                }
            )
            true
        }
        findPreference<Preference>("pcs_open")?.setOnPreferenceClickListener {
            (activity as? SettingsActivity)?.showTab(R.xml.prefs_pcs)
            true
        }
        updateSync()
    }

    /** Sync status, the PCs seen, and a name the PC may just have given this tablet. */
    private fun updateSync() {
        if (!isAdded) return
        val status = findPreference<Preference>("profile_sync_status") ?: return
        val context = requireContext()
        status.summary = DeviceSync.statusText(context)
        findPreference<Preference>("profile_sync_now")?.isEnabled = DeviceSync.enabled
        findPreference<EditTextPreference>("device_name")?.let { pref ->
            val stored = preferenceManager.sharedPreferences?.getString("device_name", null).orEmpty()
            if (pref.text.orEmpty() != stored) pref.text = stored
        }
    }

    private val syncListener: () -> Unit = { updateSync() }

    // endregion

    /** Pushes the Connection settings to a running listener and refreshes what is shown. */
    private fun applyConnection() {
        if (!isAdded) return
        com.supermarsx.uberdisplay.AppServices.connectionController
            .configure(SessionUi.settings(requireContext()))
        updateConnectionDependents()
        updateAddress()
        updateTransportStatus()
    }

    private fun updateConnectionDependents() {
        val settings = SessionUi.settings(requireContext())
        // The USB mode is a sub-setting of "USB cable": greyed out while Wi-Fi is chosen.
        findPreference<ListPreference>("connection_usb_mode")?.let { pref ->
            pref.isEnabled = settings.usbMode
            // Home may have changed it while this screen was in the background.
            if (pref.value != settings.usbKind) pref.value = settings.usbKind
        }
        // Shown always; a row that does not apply to the chosen USB mode is disabled and
        // its summary says which mode it belongs to.
        fun modeRow(key: String, applies: Boolean, summary: Int, reason: Int) {
            findPreference<Preference>(key)?.apply {
                isEnabled = applies
                setSummary(if (applies) summary else reason)
            }
        }
        modeRow(
            "usb_tether_settings", settings.usbTether,
            R.string.usb_action_tether_summary, R.string.usb_row_needs_tether
        )
        modeRow(
            "usb_accessory_connect", settings.usbAccessory,
            R.string.usb_action_connect_summary, R.string.usb_row_needs_accessory
        )
        // "Turn on USB tethering" only exists through the root module, when it says it can.
        findPreference<Preference>("usb_tether_root_on")?.let { pref ->
            val prefs = preferenceManager.sharedPreferences
            if (prefs == null || !prefs.getBoolean(com.supermarsx.uberdisplay.transport.RootTether.KEY_USE_ROOT, false)) {
                pref.isVisible = false
            } else {
                Thread {
                    val handshake = RootModuleStatus.checkHandshakeCaps()
                    val offered = com.supermarsx.uberdisplay.transport.RootTether.offered(prefs, handshake.ok, handshake.caps)
                    activity?.runOnUiThread {
                        if (isAdded) {
                            pref.isVisible = offered
                            pref.isEnabled = settings.usbTether
                        }
                    }
                }.start()
            }
        }
        findPreference<Preference>("tether_announce_note")?.let { pref ->
            pref.summary = getString(R.string.tether_announce_note_summary) + "\n\n" +
                if (com.supermarsx.uberdisplay.transport.TetherBeaconService.announcing) {
                    getString(R.string.tether_announce_on, com.supermarsx.uberdisplay.transport.TetherBeacon.PORT.toString())
                } else {
                    getString(R.string.tether_announce_off)
                }
        }
        findPreference<Preference>("connection_single_host")?.isEnabled = settings.allow == "single"
        findPreference<Preference>("connection_approved_manage")?.apply {
            isEnabled = settings.allow == "approved"
            summary = if (settings.approved.isEmpty()) {
                getString(R.string.pref_conn_approved_none)
            } else {
                resources.getQuantityString(
                    R.plurals.pref_conn_approved_count, settings.approved.size, settings.approved.size
                )
            }
        }
    }

    private fun manageApprovedHosts() {
        val context = requireContext()
        val prefs = preferenceManager.sharedPreferences ?: return
        val hosts = prefs.getStringSet(ConnectionSettings.KEY_APPROVED, emptySet()).orEmpty().sorted()
        val builder = com.google.android.material.dialog.MaterialAlertDialogBuilder(context)
            .setTitle(R.string.pref_conn_approved)
        if (hosts.isEmpty()) {
            builder.setMessage(R.string.pref_conn_approved_empty)
                .setPositiveButton(android.R.string.ok, null)
                .show()
            return
        }
        val keep = BooleanArray(hosts.size) { true }
        fun save(remaining: Set<String>) {
            prefs.edit().putStringSet(ConnectionSettings.KEY_APPROVED, remaining).apply()
            applyConnection()
        }
        builder
            .setMultiChoiceItems(hosts.toTypedArray(), keep) { _, which, checked -> keep[which] = checked }
            .setPositiveButton(R.string.macro_save) { _, _ ->
                save(hosts.filterIndexed { index, _ -> keep[index] }.toSet())
            }
            .setNeutralButton(R.string.pref_conn_approved_clear) { _, _ -> save(emptySet()) }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun updateAddress() {
        val context = requireContext()
        val pref = findPreference<Preference>("device_address") ?: return
        val usbStatus = com.supermarsx.uberdisplay.ui.UsbStatus
        val settings = SessionUi.settings(context)
        val facts = if (settings.usbMode) usbStatus.gather(context) else null
        findPreference<Preference>("usb_check")?.summary =
            if (facts == null) getString(R.string.usb_status_not_usb) else usbStatus.text(context, facts)
        findPreference<Preference>("aoap_status")?.summary = when {
            !settings.usbAccessory -> getString(R.string.aoap_status_summary)
            facts != null -> usbStatus.nextText(context, facts)
            else -> getString(R.string.aoap_status_waiting)
        }
        val port = getString(R.string.address_port, SessionUi.port(context))
        val addresses = SessionUi.addresses(context)
        pref.summary = when {
            settings.usbAccessory -> getString(R.string.address_usb)
            settings.usbTether -> (facts?.tether?.address ?: getString(R.string.address_tether_off)) +
                "  ·  " + port
            SessionUi.isUsbMode(context) -> getString(R.string.address_usb) + "  ·  " + port
            addresses.isEmpty() -> getString(R.string.address_none_hint)
            else -> addresses.joinToString("\n") + "\n" + port
        }
    }

    // endregion

    private fun wirePenTest() {
        for ((key, calibrate) in listOf("pen_test_open" to false, "pen_calibrate_open" to true)) {
            findPreference<Preference>(key)?.setOnPreferenceClickListener {
                startActivity(
                    Intent(requireContext(), com.supermarsx.uberdisplay.ui.PenTestActivity::class.java)
                        .putExtra(com.supermarsx.uberdisplay.ui.PenTestActivity.EXTRA_CALIBRATE, calibrate)
                )
                true
            }
        }
    }

    private fun wireLicenses() {
        val context = requireContext()
        findPreference<Preference>("licenses_open")?.setOnPreferenceClickListener {
            startActivity(Intent(context, LibrariesActivity::class.java))
            true
        }
        findPreference<Preference>("about_license")?.setOnPreferenceClickListener {
            startActivity(
                Intent(context, LibrariesActivity::class.java)
                    .putExtra(LibrariesActivity.EXTRA_SHOW_TEXT, "licenses/UberDisplay-MIT.txt")
                    .putExtra(LibrariesActivity.EXTRA_TITLE, getString(R.string.pref_about_license))
            )
            true
        }
        for ((key, url) in listOf("about_docs" to R.string.about_docs_url, "about_source" to R.string.about_source_url)) {
            findPreference<Preference>(key)?.setOnPreferenceClickListener {
                try {
                    startActivity(Intent(Intent.ACTION_VIEW, android.net.Uri.parse(getString(url))))
                } catch (_: android.content.ActivityNotFoundException) {
                    toast(R.string.about_no_browser)
                }
                true
            }
        }
        findPreference<Preference>("about_app")?.summary = getString(R.string.about_app_summary)
        findPreference<Preference>("about_host_third_party")?.apply {
            // Only when the host's own list was bundled with this build.
            isVisible = LibrariesActivity.credits(context)?.hostListBundled == true
            setOnPreferenceClickListener {
                startActivity(
                    Intent(context, LibrariesActivity::class.java)
                        .putExtra(LibrariesActivity.EXTRA_SHOW_TEXT, LibrariesActivity.HOST_LIST)
                        .putExtra(LibrariesActivity.EXTRA_TITLE, getString(R.string.libraries_host_title))
                )
                true
            }
        }
        findPreference<Preference>("about_credits")?.apply {
            val credits = LibrariesActivity.credits(context)
            if (credits == null) {
                summary = getString(R.string.about_credits_unavailable)
                isSelectable = false
                return@apply
            }
            summary = getString(R.string.about_credits_fonts, credits.fonts.joinToString(", ") { it.first }) +
                "\n" + resources.getQuantityString(
                    R.plurals.about_credits_artwork, credits.works.size, credits.works.size
                )
            setOnPreferenceClickListener {
                val lines = ArrayList<String>()
                lines += getString(R.string.about_credits_fonts_header)
                credits.fonts.mapTo(lines) { getString(R.string.about_credits_font_line, it.first, it.second) }
                lines += ""
                lines += getString(R.string.about_credits_artwork_header)
                credits.works.mapTo(lines) {
                    getString(R.string.about_credits_work_line, it.title, it.artist, it.date)
                }
                if (credits.note.isNotEmpty()) lines += listOf("", credits.note)
                com.google.android.material.dialog.MaterialAlertDialogBuilder(context)
                    .setTitle(R.string.about_credits_title)
                    .setMessage(lines.joinToString("\n"))
                    .setPositiveButton(android.R.string.ok, null)
                    .show()
                true
            }
        }
        findPreference<Preference>("about_device")?.summary = getString(
            R.string.about_device_summary,
            listOfNotNull(android.os.Build.MANUFACTURER, android.os.Build.MODEL).joinToString(" "),
            android.os.Build.VERSION.RELEASE ?: "",
            android.os.Build.VERSION.SDK_INT
        )
        (activity as? SettingsActivity)?.let { host ->
            findPreference<Preference>("settings_export")?.setOnPreferenceClickListener {
                host.startExport()
                true
            }
            findPreference<Preference>("settings_import")?.setOnPreferenceClickListener {
                host.startImport()
                true
            }
            findPreference<Preference>("settings_reset_all")?.setOnPreferenceClickListener {
                host.confirmResetAll()
                true
            }
        }
    }

    // region defaults and reset

    private val defaults: Map<String, SettingsDefaults.Spec> by lazy {
        SettingsDefaults.load(resources, requireArguments().getInt(ARG_SCREEN))
    }

    private fun isChanged(pref: Preference): Boolean {
        val spec = defaults[pref.key ?: return false] ?: return false
        return SettingsDefaults.differs(spec, preferenceManager.sharedPreferences?.all?.get(spec.key))
    }

    private fun changedIn(group: PreferenceGroup): List<Preference> {
        val out = ArrayList<Preference>()
        for (i in 0 until group.preferenceCount) {
            val pref = group.getPreference(i)
            if (pref is PreferenceGroup) out.addAll(changedIn(pref)) else if (isChanged(pref)) out.add(pref)
        }
        return out
    }

    /**
     * Puts one setting back to the default from the XML. It goes through the preference's
     * own change listener and setter, exactly as a manual change would.
     */
    private fun resetPreference(pref: Preference) {
        val spec = defaults[pref.key ?: return] ?: return
        val value = spec.default
        when (pref) {
            is TwoStatePreference -> {
                val wanted = value == true
                if (pref.isChecked != wanted && pref.callChangeListener(wanted)) pref.isChecked = wanted
            }
            is SeekBarPreference -> {
                val wanted = value as? Int ?: 0
                if (pref.callChangeListener(wanted)) pref.value = wanted
            }
            is ListPreference -> {
                val wanted = value as? String
                if (pref.callChangeListener(wanted)) pref.value = wanted
            }
            is EditTextPreference -> {
                val wanted = (value as? String).orEmpty()
                if (pref.callChangeListener(wanted)) pref.text = wanted
            }
        }
    }

    private fun resetAll(prefs: List<Preference>) {
        for (pref in prefs) resetPreference(pref)
        toast(R.string.reset_done)
        refreshRows()
    }

    @android.annotation.SuppressLint("NotifyDataSetChanged")
    private fun refreshRows() {
        view?.post { if (isAdded) listView?.adapter?.notifyDataSetChanged() }
    }

    private fun confirmReset(title: CharSequence, prefs: List<Preference>) {
        if (prefs.isEmpty()) {
            toast(R.string.reset_nothing)
            return
        }
        val names = prefs.take(6).joinToString("\n") { "\u2022 " + (it.title ?: it.key) } +
            if (prefs.size > 6) "\n\u2026" else ""
        com.google.android.material.dialog.MaterialAlertDialogBuilder(requireContext())
            .setTitle(title)
            .setMessage(
                resources.getQuantityString(R.plurals.reset_message, prefs.size, prefs.size) + "\n\n" + names
            )
            .setPositiveButton(R.string.reset_confirm) { _, _ -> resetAll(prefs) }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    /** "Reset this tab": every changed setting on this tab, after a confirmation. */
    fun confirmResetTab() {
        confirmReset(getString(R.string.reset_tab), changedIn(preferenceScreen))
    }

    private fun describe(pref: Preference, value: Any?): String = when {
        pref is TwoStatePreference -> getString(if (value == true) R.string.value_on else R.string.value_off)
        pref is ListPreference -> {
            val at = pref.findIndexOfValue(value as? String)
            if (at >= 0) pref.entries[at].toString() else (value as? String).orEmpty()
        }
        value is String && value.isEmpty() || value == null -> getString(R.string.value_empty)
        else -> value.toString()
    }

    private fun showRowMenu(anchor: View, pref: Preference) {
        val spec = defaults[pref.key] ?: return
        val context = requireContext()
        val stored = preferenceManager.sharedPreferences?.all?.get(spec.key) ?: spec.default
        val menu = android.widget.PopupMenu(context, anchor, android.view.Gravity.END)
        menu.menu.add(0, 1, 0, getString(R.string.reset_to_default, describe(pref, spec.default)))
            .isEnabled = isChanged(pref)
        if (pref !is TwoStatePreference) menu.menu.add(0, 2, 1, R.string.copy_value)
        menu.setOnMenuItemClickListener { item ->
            when (item.itemId) {
                1 -> {
                    resetPreference(pref)
                    refreshRows()
                }
                2 -> {
                    val clipboard = context.getSystemService(android.content.Context.CLIPBOARD_SERVICE)
                        as? android.content.ClipboardManager
                    clipboard?.setPrimaryClip(
                        android.content.ClipData.newPlainText(pref.title, stored?.toString().orEmpty())
                    )
                    toast(R.string.copy_value_done)
                }
            }
            true
        }
        menu.show()
    }

    /**
     * Rows are bound by the library; this adds, to whatever row it produced, the marker and
     * reset button for a changed setting and the long-press menu.
     */
    @android.annotation.SuppressLint("RestrictedApi")
    override fun onCreateAdapter(preferenceScreen: PreferenceScreen): RecyclerView.Adapter<*> =
        object : androidx.preference.PreferenceGroupAdapter(preferenceScreen) {
            override fun onBindViewHolder(holder: PreferenceViewHolder, position: Int) {
                super.onBindViewHolder(holder, position)
                getItem(position)?.let { decorateRow(holder, it) }
            }
        }

    private fun decorateRow(holder: PreferenceViewHolder, pref: Preference) {
        val row = holder.itemView
        val resettable = pref !is PreferenceGroup && defaults.containsKey(pref.key)
        val sectionChanges = if (pref is PreferenceCategory) changedIn(pref) else emptyList()
        val changed = if (pref is PreferenceCategory) sectionChanges.isNotEmpty() else resettable && isChanged(pref)

        // A gold dot after the title marks a setting that is not at its default.
        (holder.findViewById(android.R.id.title) as? TextView)?.let { title ->
            title.setCompoundDrawablesRelativeWithIntrinsicBounds(
                0, 0, if (changed && resettable) R.drawable.pref_changed_dot else 0, 0
            )
            title.compoundDrawablePadding = (8 * resources.displayMetrics.density).toInt()
        }

        var button = row.findViewById<android.widget.ImageButton>(R.id.pref_reset_button)
        if (changed && button == null && row is android.widget.LinearLayout &&
            row.orientation == android.widget.LinearLayout.HORIZONTAL
        ) {
            val size = (48 * resources.displayMetrics.density).toInt()
            button = android.widget.ImageButton(row.context).apply {
                id = R.id.pref_reset_button
                setImageResource(R.drawable.ic_reset)
                imageTintList = androidx.core.content.ContextCompat.getColorStateList(context, R.color.ud_gold)
                val ripple = android.util.TypedValue()
                context.theme.resolveAttribute(
                    android.R.attr.selectableItemBackgroundBorderless, ripple, true
                )
                setBackgroundResource(ripple.resourceId)
            }
            row.addView(
                button,
                android.widget.LinearLayout.LayoutParams(size, size).apply {
                    gravity = android.view.Gravity.CENTER_VERTICAL
                }
            )
        }
        button?.apply {
            visibility = if (changed) View.VISIBLE else View.GONE
            if (pref is PreferenceCategory) {
                contentDescription = getString(R.string.reset_section_named, pref.title ?: "")
                setOnClickListener {
                    confirmReset(getString(R.string.reset_section_named, pref.title ?: ""), changedIn(pref))
                }
            } else {
                contentDescription = getString(R.string.reset_setting_named, pref.title ?: "")
                setOnClickListener {
                    resetPreference(pref)
                    refreshRows()
                }
            }
        }

        if (resettable) {
            row.setOnLongClickListener {
                showRowMenu(it, pref)
                true
            }
        } else {
            row.setOnLongClickListener(null)
            row.isLongClickable = false
        }
    }

    private val rowRefresher =
        android.content.SharedPreferences.OnSharedPreferenceChangeListener { _, _ -> refreshRows() }

    override fun onStart() {
        super.onStart()
        preferenceManager.sharedPreferences?.registerOnSharedPreferenceChangeListener(rowRefresher)
        DeviceSync.addStatusListener(syncListener)
    }

    override fun onStop() {
        super.onStop()
        preferenceManager.sharedPreferences?.unregisterOnSharedPreferenceChangeListener(rowRefresher)
        DeviceSync.removeStatusListener(syncListener)
    }

    // endregion

    // region search highlight

    /** Scrolls to the setting a search result pointed at and flashes it. */
    fun highlightPending() {
        val host = activity as? SettingsActivity ?: return
        val key = host.takeHighlight(requireArguments().getInt(ARG_SCREEN)) ?: return
        val target = findPreference<Preference>(key) ?: return
        scrollToPreference(key)
        flash(key, FLASH_TRIES)
    }

    private fun flash(key: String, triesLeft: Int) {
        val list = listView ?: return
        list.postDelayed({
            if (!isAdded) return@postDelayed
            val position = (list.adapter as? androidx.preference.PreferenceGroup.PreferencePositionCallback)
                ?.getPreferenceAdapterPosition(key) ?: -1
            val row = list.findViewHolderForAdapterPosition(position)?.itemView
            if (row == null) {
                if (triesLeft > 0) flash(key, triesLeft - 1)
                return@postDelayed
            }
            val tint = android.graphics.drawable.ColorDrawable(
                androidx.core.content.ContextCompat.getColor(row.context, R.color.ud_gold)
            )
            tint.setBounds(0, 0, row.width, row.height)
            tint.alpha = 0
            row.overlay.add(tint)
            android.animation.ValueAnimator.ofInt(0, 90, 0, 90, 0).apply {
                duration = 1400
                addUpdateListener {
                    tint.alpha = it.animatedValue as Int
                    row.invalidate()
                }
                addListener(object : android.animation.AnimatorListenerAdapter() {
                    override fun onAnimationEnd(animation: android.animation.Animator) {
                        row.overlay.remove(tint)
                    }
                })
                start()
            }
        }, 180)
    }

    // endregion

    private fun wireAppearance() {
        findPreference<Preference>("app_theme")?.setOnPreferenceChangeListener { pref, _ ->
            // Applied after the new value is stored.
            pref.context.let { context ->
                view?.post { com.supermarsx.uberdisplay.UberDisplayApp.applyTheme(context) }
            }
            true
        }
        for (key in listOf("backdrop_enabled", "backdrop_fade")) {
            findPreference<Preference>(key)?.setOnPreferenceChangeListener { _, _ ->
                view?.post { activity?.recreate() }
                true
            }
        }
        wireMenuButton()
    }

    /** The Menu button rows: the reset, and the two rows that depend on the auto-hide choice. */
    private fun wireMenuButton() {
        val mode = findPreference<ListPreference>("menu_button_auto_hide") ?: return
        fun update(value: String?) {
            // Shown disabled with the reason rather than hidden.
            findPreference<Preference>("menu_button_hide_delay")?.apply {
                isEnabled = value != "never"
                setSummary(if (isEnabled) R.string.pref_menu_button_delay_summary else R.string.pref_menu_button_delay_off)
            }
            findPreference<Preference>("menu_button_idle_opacity")?.apply {
                isEnabled = value != "never" && value != "hide"
                setSummary(if (isEnabled) R.string.pref_menu_button_opacity_summary else R.string.pref_menu_button_opacity_off)
            }
        }
        update(mode.value)
        mode.setOnPreferenceChangeListener { _, value ->
            update(value as? String)
            true
        }
        findPreference<Preference>("menu_button_reset")?.setOnPreferenceClickListener {
            val context = requireContext()
            com.supermarsx.uberdisplay.ui.MenuButtonController.resetPositions(
                androidx.preference.PreferenceManager.getDefaultSharedPreferences(context)
            )
            android.widget.Toast.makeText(context, R.string.menu_button_reset_done, android.widget.Toast.LENGTH_SHORT).show()
            true
        }
    }

    private fun wireMacros() {
        val context = requireContext()
        findPreference<Preference>("macro_deck_open")?.setOnPreferenceClickListener {
            startActivity(Intent(context, com.supermarsx.uberdisplay.ui.MacroDeckActivity::class.java))
            true
        }
        findPreference<Preference>("macro_deck_reset")?.setOnPreferenceClickListener {
            com.supermarsx.uberdisplay.input.MacroRepository(context).reset()
            android.widget.Toast.makeText(context, R.string.macro_reset_done, android.widget.Toast.LENGTH_SHORT).show()
            true
        }
        // Refuse shortcuts the sender could not play back.
        val shortcutKeys = listOf(
            "gesture_two_finger_tap", "gesture_three_finger_tap", "pen_macro_click",
            "pen_macro_double_click", "pen_macro_swipe_up", "pen_macro_swipe_down",
            "pen_macro_swipe_left", "pen_macro_swipe_right", "sonarpen_button_macro",
            "touchpad_custom_a", "touchpad_custom_b", "touchpad_custom_c"
        )
        for (key in shortcutKeys) {
            findPreference<Preference>(key)?.setOnPreferenceChangeListener { _, value ->
                val text = (value as? String).orEmpty().trim()
                val ok = text.isEmpty() || com.supermarsx.uberdisplay.input.Macro.isValid(text)
                if (!ok) {
                    android.widget.Toast.makeText(context, R.string.macro_keys_invalid, android.widget.Toast.LENGTH_SHORT).show()
                }
                ok
            }
        }
        findPreference<Preference>("pen_reset")?.setOnPreferenceClickListener {
            confirmResetTab()
            true
        }
    }

    private fun wireAbout() {
        updateAddress()

        findPreference<Preference>("action_menu_edit")?.setOnPreferenceClickListener {
            startActivity(
                Intent(requireContext(), com.supermarsx.uberdisplay.ui.ActionMenuEditActivity::class.java)
            )
            true
        }
        findPreference<Preference>("replay_guide")?.setOnPreferenceClickListener {
            startActivity(
                Intent(requireContext(), com.supermarsx.uberdisplay.ui.OnboardingActivity::class.java)
            )
            true
        }
        findPreference<Preference>("app_permissions")?.setOnPreferenceClickListener {
            startActivity(
                Intent(
                    android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    android.net.Uri.fromParts("package", requireContext().packageName, null)
                )
            )
            true
        }
        findPreference<Preference>("app_version")?.summary = runCatching {
            val context = requireContext()
            val info = context.packageManager.getPackageInfo(context.packageName, 0)
            val code = androidx.core.content.pm.PackageInfoCompat.getLongVersionCode(info)
            val debug = context.applicationInfo.flags and
                android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0
            getString(
                R.string.about_version_summary,
                info.versionName ?: "",
                code,
                getString(if (debug) R.string.about_build_debug else R.string.about_build_release)
            )
        }.getOrNull()
    }

    // region this device

    private fun updateDeviceDisplay() {
        if (findPreference<Preference>("device_display_now") == null &&
            findPreference<Preference>("device_display_report") == null
        ) return
        val context = requireContext().applicationContext
        // Listing the decoders is slow the first time.
        Thread({
            val snapshot = try {
                com.supermarsx.uberdisplay.media.DeviceDisplay.probe(context)
            } catch (e: RuntimeException) {
                Diagnostics.logError("display_probe_failed", e)
                return@Thread
            }
            Diagnostics.logInfo("display_caps " + com.supermarsx.uberdisplay.media.DeviceDisplay.summary(snapshot))
            view?.post { if (isAdded) showDeviceDisplay(snapshot) }
        }, "display-probe").start()
    }

    private fun showDeviceDisplay(snapshot: com.supermarsx.uberdisplay.media.DeviceDisplay.Snapshot) {
        val display = com.supermarsx.uberdisplay.media.DeviceDisplay
        val now = getString(
            R.string.device_now_summary, snapshot.current.width, snapshot.current.height,
            display.formatHz(snapshot.current.refresh), snapshot.densityDpi
        )
        val max = snapshot.maxResolution
        val most = getString(
            R.string.device_max_summary, max.width, max.height, display.formatHz(snapshot.maxRefresh),
            display.hdrNames(snapshot.hdrMask).joinToString(", ").ifEmpty { getString(R.string.device_hdr_none) }
        )
        val modes = snapshot.modes.map {
            getString(R.string.device_mode_line, it.width, it.height, display.formatHz(it.refresh))
        }
        val codecs = snapshot.codecs.map {
            getString(
                R.string.device_codec_line, display.codecName(it.codecId),
                getString(if (it.hardware) R.string.device_codec_hardware else R.string.device_codec_software),
                it.maxWidth, it.maxHeight, it.maxFpsAtMax
            ) + (display.rateFor(snapshot, it.codecId)?.let { rate ->
                getString(R.string.device_codec_rate_at, rate.fps, rate.width, rate.height)
            } ?: "")
        }.ifEmpty { listOf(getString(R.string.device_codecs_none)) }
        val note = getString(R.string.device_natural_note)
        findPreference<Preference>("device_display_now")?.summary = now
        findPreference<Preference>("device_display_max")?.summary = most
        findPreference<Preference>("device_display_codecs")?.summary = codecs.joinToString("\n")
        fun dialog(title: Int, lines: List<String>) {
            com.google.android.material.dialog.MaterialAlertDialogBuilder(requireContext())
                .setTitle(title)
                .setMessage(lines.joinToString("\n"))
                .setPositiveButton(android.R.string.ok, null)
                .show()
        }
        findPreference<Preference>("device_display_modes")?.apply {
            summary = resources.getString(R.string.device_modes_summary, modes.size)
            setOnPreferenceClickListener {
                dialog(R.string.pref_device_modes, modes + "" + note)
                true
            }
        }
        findPreference<Preference>("device_display_report")?.apply {
            summary = now + "\n" + most
            setOnPreferenceClickListener {
                dialog(
                    R.string.pref_device_report,
                    listOf(getString(R.string.pref_device_now) + ": " + now, most, "") +
                        codecs + "" + (listOf(getString(R.string.pref_device_modes) + ":") + modes) + "" + note
                )
                true
            }
        }
    }

    // endregion

    // What the cable, the accessory and the tether are doing changes without telling us.
    private val usbTicker = object : Runnable {
        override fun run() {
            if (!isAdded || !isResumed) return
            updateAddress()
            view?.postDelayed(this, 2000)
        }
    }

    override fun onPause() {
        super.onPause()
        view?.removeCallbacks(usbTicker)
    }

    /** The Battery rows of the Advanced tab: live state, the system screen, the list. */
    private fun updateBattery() {
        val context = context ?: return
        findPreference<Preference>("battery_status")?.summary =
            com.supermarsx.uberdisplay.power.BatterySaver.describe(context)
        findPreference<Preference>("battery_optimisation")?.apply {
            setSummary(
                if (com.supermarsx.uberdisplay.power.BatterySaver.exempt(context)) R.string.battery_optimisation_exempt
                else R.string.battery_optimisation_restricted
            )
            setOnPreferenceClickListener {
                if (!com.supermarsx.uberdisplay.power.BatterySaver.openOptimisationSettings(context)) {
                    setSummary(R.string.battery_optimisation_unavailable)
                }
                true
            }
        }
        val mode = findPreference<androidx.preference.ListPreference>("battery_saver_mode")
        val below = findPreference<Preference>("battery_saver_below")
        below?.isEnabled = mode?.value == com.supermarsx.uberdisplay.power.BatteryPolicy.MODE_BELOW
        mode?.setOnPreferenceChangeListener { _, value ->
            below?.isEnabled = value == com.supermarsx.uberdisplay.power.BatteryPolicy.MODE_BELOW
            view?.post { updateBattery() }
            true
        }
        findPreference<Preference>("permissions_open")?.setOnPreferenceClickListener {
            startActivity(Intent(context, com.supermarsx.uberdisplay.ui.PermissionsActivity::class.java))
            true
        }
    }

    override fun onResume() {
        super.onResume()
        // The refresh rates on offer are the display's own, read each time the tab shows.
        findPreference<ListPreference>(com.supermarsx.uberdisplay.ui.RefreshMode.KEY)
            ?.let { com.supermarsx.uberdisplay.ui.RefreshSetting.bind(it) }
        updateDeviceDisplay()
        updateBattery()
        if (findPreference<Preference>("usb_check") != null) {
            com.supermarsx.uberdisplay.transport.AccessoryLink.refresh()
            view?.removeCallbacks(usbTicker)
            view?.postDelayed(usbTicker, 2000)
        }
        updateRootStatus()
        updateSonarPenStatus()
        updateTransportStatus()
        updateAddress()
        updateSync()
        if (findPreference<Preference>("connection_allow") != null) updateConnectionDependents()
        highlightPending()
    }

    private fun updateRootStatus() {
        val statusPref = findPreference<Preference>("root_module_status") ?: return
        statusPref.summary = getString(R.string.root_module_status_checking)

        Thread {
            val handshake = RootModuleStatus.checkHandshakeCaps()
            val socketPresent = RootModuleStatus.isSocketPresent()
            activity?.runOnUiThread {
                statusPref.summary = when {
                    handshake.ok -> {
                        val capsHex = "0x" + handshake.caps.toString(16).padStart(8, '0')
                        getString(R.string.root_module_status_detected_with_caps, capsHex)
                    }
                    !socketPresent -> getString(R.string.root_module_status_not_detected)
                    else -> getString(R.string.root_module_status_unreachable_detail)
                }
            }
        }.start()
    }

    private fun wireSonarPenPreferences() {
        val calibratePref = findPreference<Preference>("sonarpen_calibrate")

        calibratePref?.setOnPreferenceClickListener {
            startActivity(Intent(requireContext(), SonarPenCalibrationActivity::class.java))
            true
        }
    }

    private fun updateSonarPenStatus() {
        val statusPref = findPreference<Preference>("sonarpen_status") ?: return
        statusPref.summary = when (SonarPenStatus.currentStatus(requireContext())) {
            SonarPenStatus.Status.UNKNOWN -> getString(R.string.sonarpen_status_unknown)
            SonarPenStatus.Status.NOT_ENABLED -> getString(R.string.sonarpen_permission_needed)
            SonarPenStatus.Status.READY -> getString(R.string.sonarpen_permission_granted)
        }
    }

    private fun wireDiagnosticsPreferences() {
        val diagnosticsPref = findPreference<SwitchPreferenceCompat>("diagnostics_enabled")
        diagnosticsPref?.setOnPreferenceChangeListener { _, newValue ->
            Diagnostics.setEnabled(newValue as Boolean)
            true
        }
        findPreference<Preference>("screen_test_open")?.setOnPreferenceClickListener {
            startActivity(
                Intent(requireContext(), com.supermarsx.uberdisplay.screentest.ScreenTestActivity::class.java)
            )
            true
        }
        // The Advanced tab and the About tab each have a row that opens the screen.
        for (key in listOf("diagnostics_open", "about_diagnostics")) {
            findPreference<Preference>(key)?.setOnPreferenceClickListener {
                startActivity(
                    Intent(requireContext(), com.supermarsx.uberdisplay.diagnostics.DiagnosticsActivity::class.java)
                )
                true
            }
        }
    }

    private fun wireActionMenuConfig() {
        val sendPref = findPreference<Preference>("action_menu_send_config")
        sendPref?.setOnPreferenceClickListener {
            val repo = ActionMenuRepository(requireContext())
            val first = repo.getItems().firstOrNull()
            if (first != null) {
                ActionMenuSender().sendConfig(first)
            } else {
                android.widget.Toast.makeText(
                    requireContext(),
                    R.string.action_menu_empty,
                    android.widget.Toast.LENGTH_SHORT
                ).show()
            }
            true
        }
    }

    private fun updateTransportStatus() {
        val tcpPortPref = findPreference<Preference>("tcp_port")
        val tcpOutboxPref = findPreference<Preference>("tcp_outbox")
        val tcpPacketsPref = findPreference<Preference>("tcp_packets")
        val tcpStateLabel = when (TransportStatus.tcpState) {
            TransportStatus.State.STOPPED -> getString(R.string.transport_state_stopped)
            TransportStatus.State.LISTENING -> getString(R.string.transport_state_listening)
            TransportStatus.State.WAITING -> getString(R.string.transport_state_waiting)
        }
        val lastSeen = formatLastConnection(TransportStatus.lastTcpConnectionAt)
        val listening = TransportStatus.tcpState == TransportStatus.State.LISTENING
        tcpPortPref?.summary = getString(
            R.string.tcp_port_summary_full,
            if (listening) TransportStatus.tcpPort else SessionUi.port(requireContext()),
            if (TransportStatus.tcpActive) getString(R.string.link_connected) else tcpStateLabel,
            TransportStatus.tcpConnections,
            TransportStatus.tcpRejected,
            lastSeen
        )
        findPreference<Preference>("tcp_last_host")?.summary =
            TransportStatus.lastHostAddress.ifEmpty { getString(R.string.tcp_last_host_none) }
        val outboxSize = com.supermarsx.uberdisplay.transport.TransportOutbox.tcpQueue.size()
        tcpOutboxPref?.summary = getString(R.string.tcp_outbox_summary, outboxSize)
        tcpPacketsPref?.summary = getString(
            R.string.tcp_packets_summary,
            TransportStatus.tcpPacketsIn,
            TransportStatus.tcpPacketsOut
        )
    }

    private fun wireTransportReset() {
        val resetPref = findPreference<Preference>("tcp_reset_counters")
        resetPref?.setOnPreferenceClickListener {
            TransportStatus.tcpPacketsIn = 0
            TransportStatus.tcpPacketsOut = 0
            TransportStatus.tcpConnections = 0
            TransportStatus.tcpRejected = 0
            TransportStatus.lastTcpConnectionAt = 0
            updateTransportStatus()
            true
        }
    }

    private fun formatLastConnection(timestamp: Long): String {
        if (timestamp <= 0) return getString(R.string.tcp_last_connection_never)
        val seconds = (System.currentTimeMillis() - timestamp) / 1000
        return getString(R.string.tcp_last_connection_seconds, seconds)
    }

    companion object {
        private const val ARG_SCREEN = "screen"
        private const val FLASH_TRIES = 4

        fun newInstance(screenRes: Int): RootSettingsFragment = RootSettingsFragment().apply {
            arguments = Bundle().apply { putInt(ARG_SCREEN, screenRes) }
        }
    }
}
