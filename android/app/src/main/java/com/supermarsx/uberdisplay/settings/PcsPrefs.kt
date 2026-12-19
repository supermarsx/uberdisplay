package com.supermarsx.uberdisplay.settings

import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.text.format.DateUtils
import android.view.View
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.TextView
import android.widget.Toast
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.preference.Preference
import androidx.preference.PreferenceCategory
import androidx.preference.PreferenceFragmentCompat
import androidx.preference.PreferenceViewHolder
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.sync.DeviceSync
import com.supermarsx.uberdisplay.transport.HostRegistry
import com.supermarsx.uberdisplay.transport.KnownHosts
import com.supermarsx.uberdisplay.transport.TransportStatus
import com.supermarsx.uberdisplay.ui.HostText
import com.supermarsx.uberdisplay.ui.SessionUi

/**
 * The PCs tab of Settings: which PC is connected now, pairing, every PC this device
 * remembers with the actions on each, and "Forget all PCs". The rows of the list are
 * made here, one per remembered PC; the rest of the tab is in `prefs_pcs.xml`.
 */
object PcsPrefs {
    private const val LIST = "cat_pcs_list"
    private const val ROW_PREFIX = "pcs_row_"

    fun wire(fragment: PreferenceFragmentCompat) {
        val list = fragment.findPreference<PreferenceCategory>(LIST) ?: return
        val context = fragment.requireContext()
        AppServices.init(context)
        val tab = Tab(fragment, list)
        fragment.findPreference<Preference>("pcs_pair")?.setOnPreferenceClickListener {
            pair(context)
            true
        }
        fragment.findPreference<Preference>("pcs_forget_all")?.setOnPreferenceClickListener {
            tab.forgetAll()
            true
        }
        fragment.lifecycle.addObserver(tab)
        tab.render()
    }

    /**
     * Pairing uses the network. While USB is the chosen connection it says so and offers
     * to switch, rather than scanning a code for a route that is not in use.
     */
    private fun pair(context: Context) {
        val scan = {
            context.startActivity(Intent(context, com.supermarsx.uberdisplay.pairing.PairActivity::class.java))
        }
        if (!SessionUi.isUsbMode(context)) {
            scan()
            return
        }
        MaterialAlertDialogBuilder(context)
            .setTitle(R.string.hosts_pair_usb_title)
            .setMessage(R.string.hosts_pair_usb_message)
            .setPositiveButton(R.string.hosts_pair_usb_switch) { _, _ ->
                SessionUi.prefs(context).edit().putString("connection_mode", "tcp").apply()
                SessionUi.restart(context)
                scan()
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    /** One remembered PC, drawn as a card with its details and its actions. */
    private class HostRow(context: Context, val bind: (View) -> Unit) : Preference(context) {
        init {
            layoutResource = R.layout.pref_host_row
            isSelectable = false
            isPersistent = false
        }

        override fun onBindViewHolder(holder: PreferenceViewHolder) {
            super.onBindViewHolder(holder)
            holder.isDividerAllowedAbove = false
            holder.isDividerAllowedBelow = false
            bind(holder.itemView)
        }
    }

    private class Tab(
        private val fragment: PreferenceFragmentCompat,
        private val list: PreferenceCategory
    ) : DefaultLifecycleObserver {
        private val handler = Handler(Looper.getMainLooper())

        /** What the list was last drawn from, so it is only rebuilt when something changed. */
        private var shown: Any? = null

        // A PC can connect or leave while the tab is open.
        private val refresh = object : Runnable {
            override fun run() {
                render()
                handler.postDelayed(this, 1000)
            }
        }

        override fun onResume(owner: LifecycleOwner) {
            handler.removeCallbacks(refresh)
            handler.post(refresh)
        }

        override fun onPause(owner: LifecycleOwner) {
            handler.removeCallbacks(refresh)
        }

        private val context: Context get() = fragment.requireContext()
        private val prefs get() = SessionUi.prefs(context)

        fun render() {
            if (!fragment.isAdded) return
            val records = HostRegistry.load(prefs)
            val current = HostText.connectedRecord(context)?.key
            fragment.findPreference<Preference>("pcs_status")?.summary = when (SessionUi.link()) {
                SessionUi.Link.LINKED -> SessionUi.connectedText(context)
                SessionUi.Link.WAITING -> context.getString(R.string.hosts_listening)
                SessionUi.Link.OFF -> context.getString(R.string.hosts_not_listening)
            }
            fragment.findPreference<Preference>("pcs_pair")?.setSummary(
                if (SessionUi.isUsbMode(context)) R.string.pcs_pair_summary_usb else R.string.pcs_pair_summary
            )
            val state = listOf(
                records, current, TransportStatus.lastHostRoute,
                HostRegistry.syncOffKeys(prefs), prefs.getBoolean(DeviceSync.KEY_ENABLED, true)
            )
            if (state == shown) return
            shown = state

            fragment.findPreference<Preference>("pcs_empty")?.isVisible = records.isEmpty()
            for (i in list.preferenceCount - 1 downTo 0) {
                val row = list.getPreference(i)
                if (row is HostRow) list.removePreference(row)
            }
            // The connected PC first, then the most recent.
            records.sortedByDescending { it.key == current }.forEachIndexed { index, record ->
                val connected = record.key == current
                list.addPreference(
                    HostRow(context) { view -> bind(view, record, connected) }.apply {
                        key = ROW_PREFIX + index
                        order = index + 1
                    }
                )
            }
        }

        private fun time(atMs: Long): String =
            if (atMs <= 0) context.getString(R.string.hosts_value_never) else DateUtils.formatDateTime(
                context, atMs,
                DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or
                    DateUtils.FORMAT_SHOW_YEAR or DateUtils.FORMAT_ABBREV_MONTH
            )

        private fun bind(row: View, record: HostRegistry.Record, connected: Boolean) {
            val context = context
            val title = HostText.title(context, record)
            row.findViewById<TextView>(R.id.hostName).text = title
            row.findViewById<View>(R.id.hostDot).visibility = if (connected) View.VISIBLE else View.GONE
            row.findViewById<View>(R.id.hostNow).visibility = if (connected) View.VISIBLE else View.GONE

            val address = when {
                record.lastAddress.isBlank() -> context.getString(R.string.hosts_value_unknown)
                // The direct USB link has no address at all.
                record.lastAddress == KnownHosts.USB_ACCESSORY -> context.getString(R.string.hosts_value_none)
                else -> record.lastAddress
            }
            val route = if (connected && TransportStatus.lastHostRoute.isNotEmpty()) {
                TransportStatus.lastHostRoute
            } else {
                record.route
            }
            val syncEverywhere = prefs.getBoolean(DeviceSync.KEY_ENABLED, true)
            val syncHere = record.key !in HostRegistry.syncOffKeys(prefs)
            val lines = ArrayList<String>()
            // Only worth a line when the user's own name hides it.
            val own = record.name?.takeIf { it.isNotBlank() && !record.label.isNullOrBlank() }
            if (own != null) lines.add(context.getString(R.string.hosts_detail_name, own))
            lines.add(
                context.getString(
                    R.string.hosts_detail_id, record.hostId ?: context.getString(R.string.hosts_value_unknown)
                )
            )
            lines.add(context.getString(R.string.hosts_detail_address, address))
            lines.add(context.getString(R.string.hosts_detail_route, context.getString(HostText.routeLabel(route))))
            lines.add(context.getString(R.string.hosts_detail_first, time(record.firstConnectedMs)))
            lines.add(context.getString(R.string.hosts_detail_last, time(record.lastConnectedMs)))
            lines.add(
                context.getString(
                    R.string.hosts_detail_approval,
                    context.getString(
                        when (record.approval) {
                            HostRegistry.APPROVAL_ALLOWED -> R.string.hosts_approval_allowed
                            HostRegistry.APPROVAL_BLOCKED -> R.string.hosts_approval_blocked
                            else -> R.string.hosts_approval_ask
                        }
                    )
                )
            )
            lines.add(
                context.getString(
                    R.string.hosts_detail_paired,
                    context.getString(if (record.paired) R.string.hosts_value_yes else R.string.hosts_value_no)
                )
            )
            lines.add(
                context.getString(
                    R.string.pcs_detail_sync,
                    context.getString(
                        when {
                            !syncEverywhere -> R.string.pcs_sync_global_off
                            syncHere -> R.string.pcs_sync_on
                            else -> R.string.pcs_sync_off
                        }
                    )
                )
            )
            row.findViewById<TextView>(R.id.hostDetails).text = lines.joinToString("\n")

            val note = row.findViewById<TextView>(R.id.hostNote)
            val notes = ArrayList<String>()
            if (record.approval == HostRegistry.APPROVAL_BLOCKED) notes.add(context.getString(R.string.hosts_blocked_note))
            // adb forward and the direct link give every PC the same "address".
            if (KnownHosts.isLoopback(record.lastAddress)) notes.add(context.getString(R.string.hosts_shared_address_note))
            note.text = notes.joinToString(" ")
            note.visibility = if (notes.isEmpty()) View.GONE else View.VISIBLE

            row.findViewById<View>(R.id.hostRename).setOnClickListener { rename(record) }
            row.findViewById<View>(R.id.hostAccess).setOnClickListener { chooseAccess(record, title, connected) }
            row.findViewById<View>(R.id.hostForget).setOnClickListener { forget(record, title) }
            row.findViewById<TextView>(R.id.hostSync).apply {
                setText(if (syncHere) R.string.pcs_action_sync_on else R.string.pcs_action_sync_off)
                // The switch for every PC is on the Connection tab; the detail line says so.
                isEnabled = syncEverywhere
                setOnClickListener {
                    HostRegistry.setSync(prefs, record.key, on = !syncHere)
                    render()
                }
            }
            row.findViewById<View>(R.id.hostUnpair).apply {
                isEnabled = record.paired
                setOnClickListener { unpair(record, title) }
            }
        }

        private fun rename(record: HostRegistry.Record) {
            val context = context
            val field = EditText(context).apply {
                setText(record.label.orEmpty())
                hint = record.name?.takeIf { it.isNotBlank() } ?: HostText.title(context, record.copy(label = null))
                setSingleLine()
                filters = arrayOf(android.text.InputFilter.LengthFilter(HostRegistry.MAX_LABEL_CHARS))
                setSelection(text.length)
            }
            val margin = context.resources.getDimensionPixelSize(R.dimen.page_padding)
            val holder = FrameLayout(context).apply {
                setPadding(margin, margin / 2, margin, 0)
                addView(field)
            }
            MaterialAlertDialogBuilder(context)
                .setTitle(R.string.hosts_rename_title)
                .setMessage(R.string.hosts_rename_help)
                .setView(holder)
                .setPositiveButton(R.string.macro_save) { _, _ ->
                    HostRegistry.setLabel(prefs, record.key, field.text.toString())
                    render()
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }

        private fun chooseAccess(record: HostRegistry.Record, title: String, connected: Boolean) {
            val values = listOf(
                HostRegistry.APPROVAL_ALLOWED, HostRegistry.APPROVAL_ASK, HostRegistry.APPROVAL_BLOCKED
            )
            val labels = arrayOf(
                context.getString(R.string.hosts_access_allow),
                context.getString(R.string.hosts_access_ask),
                context.getString(R.string.hosts_access_block)
            )
            MaterialAlertDialogBuilder(context)
                .setTitle(context.getString(R.string.hosts_access_title, title))
                .setSingleChoiceItems(labels, values.indexOf(record.approval)) { dialog, which ->
                    dialog.dismiss()
                    val approval = values[which]
                    if (approval != record.approval) {
                        HostRegistry.setApproval(prefs, record.key, approval)
                        applyToListener(dropNow = connected && approval == HostRegistry.APPROVAL_BLOCKED)
                        render()
                    }
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }

        private fun forgetKey(record: HostRegistry.Record) {
            // Forgetting a paired PC also discards the key made when it was paired.
            if (record.paired) record.hostId?.let {
                com.supermarsx.uberdisplay.pairing.PairKeyStore.of(context).remove(it)
            }
        }

        private fun forget(record: HostRegistry.Record, title: String) {
            MaterialAlertDialogBuilder(context)
                .setTitle(context.getString(R.string.hosts_forget_title, title))
                .setMessage(R.string.hosts_forget_message)
                .setPositiveButton(R.string.hosts_action_forget) { _, _ ->
                    HostRegistry.forget(prefs, record.key)
                    forgetKey(record)
                    applyToListener(dropNow = false)
                    render()
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }

        private fun unpair(record: HostRegistry.Record, title: String) {
            MaterialAlertDialogBuilder(context)
                .setTitle(context.getString(R.string.pcs_unpair_title, title))
                .setMessage(R.string.pcs_unpair_message)
                .setPositiveButton(R.string.pcs_action_unpair) { _, _ ->
                    forgetKey(record)
                    HostRegistry.removePairing(prefs, record.key)
                    render()
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }

        fun forgetAll() {
            val records = HostRegistry.load(prefs)
            if (records.isEmpty()) {
                Toast.makeText(context, R.string.pcs_forget_all_none, Toast.LENGTH_SHORT).show()
                return
            }
            MaterialAlertDialogBuilder(context)
                .setTitle(R.string.pcs_forget_all_title)
                .setMessage(R.string.pcs_forget_all_message)
                .setPositiveButton(R.string.hosts_action_forget) { _, _ ->
                    records.forEach(::forgetKey)
                    HostRegistry.forgetAll(prefs)
                    applyToListener(dropNow = false)
                    Toast.makeText(context, R.string.pcs_forget_all_done, Toast.LENGTH_SHORT).show()
                    render()
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }

        /** Hands the new choices to a running listener; a PC that was just blocked is dropped. */
        private fun applyToListener(dropNow: Boolean) {
            AppServices.connectionController.configure(SessionUi.settings(context))
            // Restarting the listener closes the open session; the PC is turned away when it retries.
            if (dropNow) SessionUi.restart(context)
        }
    }
}
