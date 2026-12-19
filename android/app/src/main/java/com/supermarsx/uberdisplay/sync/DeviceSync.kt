package com.supermarsx.uberdisplay.sync

import android.app.Application
import android.content.Context
import android.content.SharedPreferences
import android.os.Handler
import android.os.Looper
import androidx.preference.PreferenceManager
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.UberDisplayApp
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.settings.SettingsDefaults
import com.supermarsx.uberdisplay.settings.SettingsProfile
import com.supermarsx.uberdisplay.transport.ClientDisplay
import com.supermarsx.uberdisplay.transport.HostLink
import com.supermarsx.uberdisplay.transport.HostRegistry
import java.io.File
import java.util.concurrent.CopyOnWriteArraySet

/**
 * The tablet's identity towards the host and the app end of profile sync: who this tablet is
 * (`DeviceInfo`), the name the host gives it (`SetName`), and keeping the synced settings in
 * step with the PC. The protocol itself is in [ProfileSyncSession]; this object connects it
 * to the preferences, the listener and the screens.
 */
object DeviceSync : HostLink.Listener {
    const val KEY_ENABLED = "profile_sync_enabled"
    const val KEY_NAME = "device_name"
    private const val KEY_DEVICE_ID = "device_id"
    private const val KEY_TIMESTAMP = "profile_timestamp_ms"
    private const val KEY_FINGERPRINT = "profile_fingerprint"
    private const val KEY_RECEIVED_SCHEMA = "profile_received_schema"
    private const val KEY_RECEIVED_FINGERPRINT = "profile_received_fingerprint"
    private const val KEY_LAST_MS = "profile_sync_last_ms"
    private const val KEY_LAST_KIND = "profile_sync_last_kind"
    private const val RECEIVED_FILE = "profile_received.json"

    /** A change is offered this long after the last edit, so a dragged slider is one offer. */
    private const val OFFER_DELAY_MS = 2_000L

    private val SCREENS = intArrayOf(
        R.xml.prefs_connection, R.xml.prefs_pcs, R.xml.prefs_display, R.xml.prefs_input, R.xml.prefs_pen,
        R.xml.prefs_advanced, R.xml.prefs_about
    )

    /** Why "Sync now" could not start. */
    enum class Refusal { OFF, NOT_CONNECTED, HOST_UNSUPPORTED }

    private class Status(
        val state: ProfileSyncSession.State,
        val problem: ProfileSyncSession.Problem?,
        val atMs: Long
    )

    private val handler by lazy { Handler(Looper.getMainLooper()) }
    private val lock = Any()

    private var app: Application? = null
    private lateinit var prefs: SharedPreferences

    /** The app preferences once the app has started; null in plain JVM tests. */
    fun prefsOrNull(): SharedPreferences? = if (::prefs.isInitialized) prefs else null
    private lateinit var profile: LocalProfile

    private var session: ProfileSyncSession? = null
    private var lastSentName: String? = null

    @Volatile
    private var status: Status? = null

    private val statusListeners = CopyOnWriteArraySet<() -> Unit>()
    private val appliedListeners = CopyOnWriteArraySet<(Set<String>) -> Unit>()

    private val schema: Map<String, SettingsDefaults.Spec> by lazy {
        val all = LinkedHashMap<String, SettingsDefaults.Spec>()
        val resources = requireNotNull(app).resources
        for (xml in SCREENS) all.putAll(SettingsDefaults.load(resources, xml))
        all
    }

    // Held here: SharedPreferences only keeps a weak reference to its listeners.
    private val prefListener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        when {
            key == KEY_NAME -> onNameChanged()
            key == KEY_ENABLED -> onEnabledChanged()
            // A null key is "everything was cleared".
            key == null || SyncedSettings.affectsProfile(key) -> scheduleOffer()
        }
    }

    private val offerLater = Runnable {
        // Stamps the change even when it cannot be offered now; the next connection offers it.
        if (profile.refresh()) send(current()?.offer())
    }

    fun install(application: Application) {
        if (app != null) return
        app = application
        prefs = PreferenceManager.getDefaultSharedPreferences(application)
        profile = LocalProfile(PrefsBackend(application))
        prefs.registerOnSharedPreferenceChangeListener(prefListener)
        HostLink.listener = this
    }

    /** On in the settings, and not switched off for the PC connected now (PCs tab). */
    val enabled: Boolean
        get() = prefs.getBoolean(KEY_ENABLED, true) && !com.supermarsx.uberdisplay.transport.HostRegistry.syncOff(
            com.supermarsx.uberdisplay.transport.HostRegistry.syncOffKeys(prefs),
            com.supermarsx.uberdisplay.transport.TransportStatus.lastHostId,
            com.supermarsx.uberdisplay.transport.TransportStatus.lastHostAddress
        )

    val connected: Boolean
        get() = current() != null

    private fun current(): ProfileSyncSession? = synchronized(lock) { session }

    private fun send(packets: List<Packet>?) {
        packets?.forEach { HostLink.send(it) }
    }

    // region identity

    /** The id that tells this tablet apart on the host: 16 random bytes, made once. */
    fun deviceId(): ByteArray = synchronized(lock) {
        DeviceProtocol.parseHex(prefs.getString(KEY_DEVICE_ID, null)) ?: run {
            val fresh = ByteArray(DeviceProtocol.DEVICE_ID_BYTES)
            java.security.SecureRandom().nextBytes(fresh)
            prefs.edit().putString(KEY_DEVICE_ID, DeviceProtocol.hex(fresh)).apply()
            fresh
        }
    }

    /** The friendly name as the host should see it; empty when the user gave none. */
    fun deviceName(): String =
        DeviceProtocol.truncate(prefs.getString(KEY_NAME, null)?.trim().orEmpty())

    fun deviceInfo(): Packet.DeviceInfo {
        val context = requireNotNull(app)
        var capabilities = DeviceProtocol.DEVICE_CAP_SET_NAME or
            DeviceProtocol.DEVICE_CAP_PROFILE_SYNC or
            DeviceProtocol.DEVICE_CAP_KEYBOARD or
            DeviceProtocol.DEVICE_CAP_MACRO_PAD or
            DeviceProtocol.DEVICE_CAP_VIDEO
        // Touch and pen are only claimed while the app would really forward them.
        val touchscreen = context.packageManager
            .hasSystemFeature(android.content.pm.PackageManager.FEATURE_TOUCHSCREEN)
        if (touchscreen && prefs.getBoolean("input_touch", true)) {
            capabilities = capabilities or DeviceProtocol.DEVICE_CAP_TOUCH
        }
        if (prefs.getBoolean("input_pen", true)) {
            capabilities = capabilities or DeviceProtocol.DEVICE_CAP_PEN
        }

        var width = 0
        var height = 0
        var refreshHz = ClientDisplay.refreshHz
        val display = (context.getSystemService(Context.DISPLAY_SERVICE)
            as? android.hardware.display.DisplayManager)?.getDisplay(android.view.Display.DEFAULT_DISPLAY)
        if (display != null) {
            // The size as currently rotated, so a landscape tablet asks for a landscape
            // picture. (The display mode's physical size ignores rotation.)
            val size = android.graphics.Point()
            @Suppress("DEPRECATION")
            display.getRealSize(size)
            width = size.x
            height = size.y
            // A session locked to portrait or landscape asks for a picture of that shape,
            // whichever way the tablet happens to be held.
            val long = maxOf(width, height)
            val short = minOf(width, height)
            when (prefs.getString("display_orientation", "auto")) {
                "portrait", "portrait_reverse" -> { width = short; height = long }
                "landscape", "landscape_reverse" -> { width = long; height = short }
            }
            if (refreshHz == 0) refreshHz = ClientDisplay.roundHz(display.refreshRate)
        }

        val version = runCatching {
            context.packageManager.getPackageInfo(context.packageName, 0).versionName
        }.getOrNull().orEmpty()
        return Packet.DeviceInfo(
            version = DeviceProtocol.DEVICE_INFO_VERSION,
            deviceId = deviceId(),
            capabilities = capabilities,
            screenWidth = width,
            screenHeight = height,
            refreshHz = refreshHz,
            name = deviceName(),
            model = listOfNotNull(android.os.Build.MANUFACTURER, android.os.Build.MODEL)
                .joinToString(" ").trim(),
            appVersion = version
        )
    }

    private fun sendDeviceInfo() {
        val info = deviceInfo()
        synchronized(lock) {
            if (session == null) return
            lastSentName = info.name
        }
        HostLink.send(info)
    }

    private fun onNameChanged() {
        val stale = synchronized(lock) { session != null && lastSentName != deviceName() }
        if (stale) sendDeviceInfo()
    }

    // endregion

    // region connection

    override fun onConnected(address: String) {
        val fresh = ProfileSyncSession(profile, { enabled }, SettingsProfile.VERSION, ::report)
        synchronized(lock) {
            session = fresh
            lastSentName = null
        }
        status = null
        // Right after Capabilities, without waiting for anything from the host.
        sendDeviceInfo()
        HostRegistry.recordConnection(
            prefs, address, com.supermarsx.uberdisplay.transport.TransportStatus.lastHostRoute,
            System.currentTimeMillis()
        )
        notifyStatus()
    }

    override fun onPacket(packet: Packet) {
        val active = current() ?: return
        when (packet) {
            is Packet.SetName -> {
                val name = DeviceProtocol.truncate(packet.name.trim())
                if (name != deviceName()) prefs.edit().putString(KEY_NAME, name).apply()
                Diagnostics.logInfo("device_name_set bytes=${name.toByteArray(Charsets.UTF_8).size}")
                // Answered with a fresh DeviceInfo even when the name was already this one.
                sendDeviceInfo()
                notifyStatus()
            }
            is Packet.Capabilities -> {
                send(active.onPacket(packet))
                notifyStatus()
            }
            else -> send(active.onPacket(packet))
        }
    }

    override fun onDisconnected() {
        synchronized(lock) {
            session = null
            lastSentName = null
        }
        // A transfer cut off half way is not a state worth showing.
        when (status?.state) {
            ProfileSyncSession.State.CHECKING, ProfileSyncSession.State.SENDING,
            ProfileSyncSession.State.RECEIVING -> status = null
            else -> Unit
        }
        notifyStatus()
    }

    // endregion

    // region sync

    private fun scheduleOffer() {
        handler.removeCallbacks(offerLater)
        handler.postDelayed(offerLater, OFFER_DELAY_MS)
    }

    private fun onEnabledChanged() {
        val active = current()
        if (enabled) {
            send(active?.offer())
        } else {
            active?.reset()
            status = null
        }
        notifyStatus()
    }

    /** "Sync now": offers the profile at once. Returns why not when it cannot. */
    fun syncNow(): Refusal? {
        if (!enabled) return Refusal.OFF
        val active = current() ?: return Refusal.NOT_CONNECTED
        if (!active.hostSyncs) return Refusal.HOST_UNSUPPORTED
        handler.removeCallbacks(offerLater)
        send(active.offer())
        return null
    }

    private fun report(state: ProfileSyncSession.State, problem: ProfileSyncSession.Problem?) {
        val now = System.currentTimeMillis()
        status = Status(state, problem, now)
        val kind = when (state) {
            ProfileSyncSession.State.SENT -> "sent"
            ProfileSyncSession.State.RECEIVED -> "received"
            ProfileSyncSession.State.UP_TO_DATE -> "same"
            else -> null
        }
        if (kind != null) {
            prefs.edit().putLong(KEY_LAST_MS, now).putString(KEY_LAST_KIND, kind).apply()
        }
        Diagnostics.logInfo("profile_sync state=$state problem=$problem")
        notifyStatus()
    }

    private fun notifyStatus() {
        handler.post { for (listener in statusListeners) listener() }
    }

    fun addStatusListener(listener: () -> Unit) = statusListeners.add(listener)

    fun removeStatusListener(listener: () -> Unit) = statusListeners.remove(listener)

    /**
     * [listener] runs on the main thread after a profile from the host was applied, with the
     * keys that changed, so an open screen can take the new values without being reopened.
     */
    fun addAppliedListener(listener: (Set<String>) -> Unit) = appliedListeners.add(listener)

    fun removeAppliedListener(listener: (Set<String>) -> Unit) = appliedListeners.remove(listener)

    private fun time(context: Context, atMs: Long): String =
        android.text.format.DateUtils.formatDateTime(
            context, atMs,
            android.text.format.DateUtils.FORMAT_SHOW_DATE or
                android.text.format.DateUtils.FORMAT_SHOW_TIME or
                android.text.format.DateUtils.FORMAT_ABBREV_MONTH
        )

    private fun lastSynced(context: Context): String {
        val at = prefs.getLong(KEY_LAST_MS, 0)
        if (at <= 0) return context.getString(R.string.sync_last_never)
        val how = when (prefs.getString(KEY_LAST_KIND, null)) {
            "sent" -> R.string.sync_last_sent
            "received" -> R.string.sync_last_received
            else -> R.string.sync_last_same
        }
        return context.getString(how, time(context, at))
    }

    /** One or two lines for Settings: what sync is doing, when it last worked, what failed. */
    fun statusText(context: Context): String {
        if (!enabled) return context.getString(R.string.sync_status_off)
        val active = current()
        val now = status
        val last = lastSynced(context)
        if (now?.state == ProfileSyncSession.State.FAILED) {
            val reason = when (now.problem) {
                ProfileSyncSession.Problem.TOO_LARGE -> R.string.sync_error_too_large
                ProfileSyncSession.Problem.NEWER_FORMAT -> R.string.sync_error_newer_format
                ProfileSyncSession.Problem.OUT_OF_ORDER -> R.string.sync_error_order
                ProfileSyncSession.Problem.CHECKSUM -> R.string.sync_error_checksum
                ProfileSyncSession.Problem.INVALID -> R.string.sync_error_invalid
                else -> R.string.sync_error_host_rejected
            }
            return context.getString(reason) + "\n" + last
        }
        if (active == null) return context.getString(R.string.sync_status_offline) + "\n" + last
        return when (now?.state) {
            ProfileSyncSession.State.CHECKING -> context.getString(R.string.sync_status_checking)
            ProfileSyncSession.State.SENDING -> context.getString(R.string.sync_status_sending)
            ProfileSyncSession.State.RECEIVING -> context.getString(R.string.sync_status_receiving)
            ProfileSyncSession.State.HOST_DISABLED ->
                context.getString(R.string.sync_status_host_off) + "\n" + last
            ProfileSyncSession.State.SENT, ProfileSyncSession.State.RECEIVED,
            ProfileSyncSession.State.UP_TO_DATE -> last
            else -> if (active.hostSyncs) {
                last
            } else {
                context.getString(R.string.sync_status_host_unsupported) + "\n" + last
            }
        }
    }

    // endregion

    /** What the diagnostics report says about sync. Plain values; null before [install]. */
    class Facts(
        val enabled: Boolean,
        val connected: Boolean,
        /** Null while no host is connected. */
        val hostSyncs: Boolean?,
        /** Name of the last reported state and problem, and when; null when nothing was reported. */
        val state: String?,
        val problem: String?,
        val stateAtMs: Long,
        /** The last completed exchange: "sent", "received" or "same", and when (0 = never). */
        val lastKind: String?,
        val lastAtMs: Long,
        val profileTimestampMs: Long
    )

    fun facts(): Facts? {
        if (app == null) return null
        val active = current()
        val now = status
        return Facts(
            enabled = enabled,
            connected = active != null,
            hostSyncs = active?.hostSyncs,
            state = now?.state?.name,
            problem = now?.problem?.name,
            stateAtMs = now?.atMs ?: 0,
            lastKind = prefs.getString(KEY_LAST_KIND, null),
            lastAtMs = prefs.getLong(KEY_LAST_MS, 0),
            profileTimestampMs = prefs.getLong(KEY_TIMESTAMP, 0)
        )
    }

    /** Keeps the profile's bookkeeping in the preferences and reads the settings from them. */
    private class PrefsBackend(private val context: Context) : LocalProfile.Backend {
        private val file = File(context.filesDir, RECEIVED_FILE)
        private var cached: LocalProfile.Saved? = null

        override val schemaVersion: Int
            get() = SettingsProfile.VERSION

        override fun load(): LocalProfile.Saved {
            cached?.let { return it }
            var received: ByteArray? = null
            if (prefs.contains(KEY_RECEIVED_FINGERPRINT)) {
                received = runCatching { file.readBytes() }.getOrNull()?.takeIf {
                    // Only a file that is whole is offered back to the host.
                    LocalProfile.fingerprint(it) == prefs.getLong(KEY_RECEIVED_FINGERPRINT, 0)
                }
            }
            return LocalProfile.Saved(
                timestampMs = prefs.getLong(KEY_TIMESTAMP, 0),
                fingerprint = if (prefs.contains(KEY_FINGERPRINT)) prefs.getLong(KEY_FINGERPRINT, 0) else null,
                received = received,
                receivedSchema = prefs.getInt(KEY_RECEIVED_SCHEMA, SettingsProfile.VERSION)
            ).also { cached = it }
        }

        override fun save(saved: LocalProfile.Saved) {
            val editor = prefs.edit().putLong(KEY_TIMESTAMP, saved.timestampMs)
            saved.fingerprint?.let { editor.putLong(KEY_FINGERPRINT, it) }
            val received = saved.received
            val stored = received != null && runCatching { file.writeBytes(received) }.isSuccess
            if (received != null && stored) {
                editor.putLong(KEY_RECEIVED_FINGERPRINT, LocalProfile.fingerprint(received))
                editor.putInt(KEY_RECEIVED_SCHEMA, saved.receivedSchema)
            } else {
                editor.remove(KEY_RECEIVED_FINGERPRINT).remove(KEY_RECEIVED_SCHEMA)
                runCatching { file.delete() }
            }
            editor.apply()
            cached = saved
        }

        override fun document(): ByteArray = SettingsProfile.toJson(
            SyncedSettings.select(prefs.all, schema),
            MacroRepository(context).load(),
            device = null,
            indent = 0
        ).toByteArray(Charsets.UTF_8)

        override fun customised(): Boolean = prefs.all.keys.any { SyncedSettings.affectsProfile(it) }

        override fun apply(document: ByteArray, schemaVersion: Int): Boolean {
            val incoming = try {
                SettingsProfile.parse(String(document, Charsets.UTF_8))
            } catch (_: SettingsProfile.InvalidProfile) {
                return false
            }
            val stored = prefs.all
            val repository = MacroRepository(context)
            val accepted = SyncedSettings.accept(incoming.settings)
            // Compared with the values in effect, so a default that is merely unset is not
            // written out as a change.
            val plan = SettingsProfile.plan(
                accepted,
                SyncedSettings.select(stored, schema),
                SyncedSettings.schema(schema).mapValues { it.value.type },
                incoming.macros,
                repository.load()
            )
            val stale = SyncedSettings.staleFrameKeys(stored, accepted)
            SettingsProfile.write(prefs, plan, stale) { repository.save(it) }

            val changed = HashSet<String>(plan.changes.keys)
            changed.addAll(stale)
            if (plan.macros != null) changed.add(SyncedSettings.MACRO_DECK_KEY)
            Diagnostics.logInfo("profile_applied changes=${changed.size} skipped=${plan.skipped.size}")
            if (changed.isNotEmpty()) {
                handler.post {
                    // The same follow-up an import does, minus restarting anything.
                    UberDisplayApp.applyTheme(context)
                    UberDisplayApp.applyRuntimeSettings(prefs)
                    for (listener in appliedListeners) listener(changed)
                }
            }
            return true
        }
    }
}
