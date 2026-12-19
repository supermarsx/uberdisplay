package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import com.supermarsx.uberdisplay.settings.SettingsDefaults
import com.supermarsx.uberdisplay.settings.SettingsDefaults.Type
import com.supermarsx.uberdisplay.settings.SettingsProfile
import com.supermarsx.uberdisplay.sync.LocalProfile
import com.supermarsx.uberdisplay.sync.ProfileSyncSession
import com.supermarsx.uberdisplay.sync.ProfileSyncSession.Problem
import com.supermarsx.uberdisplay.sync.ProfileSyncSession.State
import com.supermarsx.uberdisplay.sync.SyncedSettings
import com.supermarsx.uberdisplay.transport.KnownHosts
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream

private const val NOW = 1_800_000_000_000L
private const val HOST_TRANSFER = 0x80000007.toInt()

class SyncedSettingsTest {
    private val schema = listOf(
        SettingsDefaults.Spec("app_theme", Type.TEXT, "system"),
        SettingsDefaults.Spec("backdrop_enabled", Type.BOOL, true),
        SettingsDefaults.Spec("kbd_layout", Type.TEXT, "auto"),
        SettingsDefaults.Spec("kbd_repeat_delay", Type.INT, 420),
        SettingsDefaults.Spec("pen_hover", Type.BOOL, true),
        SettingsDefaults.Spec("pen_macro_click", Type.TEXT, null),
        SettingsDefaults.Spec("pen_offset_x", Type.INT, 0),
        SettingsDefaults.Spec("pen_margin_y", Type.INT, 0),
        SettingsDefaults.Spec("macro_size", Type.TEXT, "medium"),
        SettingsDefaults.Spec("sonarpen_session", Type.BOOL, false),
        SettingsDefaults.Spec("connection_port", Type.TEXT, "1445"),
        SettingsDefaults.Spec("connection_allow", Type.TEXT, "anyone"),
        SettingsDefaults.Spec("connection_single_host", Type.TEXT, null),
        SettingsDefaults.Spec("connection_mode", Type.TEXT, "tcp"),
        SettingsDefaults.Spec("device_name", Type.TEXT, null),
        SettingsDefaults.Spec("profile_sync_enabled", Type.BOOL, true),
        SettingsDefaults.Spec("display_orientation", Type.TEXT, "auto"),
        SettingsDefaults.Spec("display_hfr", Type.BOOL, true),
        SettingsDefaults.Spec("decoder_low_latency", Type.BOOL, true),
        SettingsDefaults.Spec("diagnostics_enabled", Type.BOOL, true),
        SettingsDefaults.Spec("use_root_module", Type.BOOL, false),
        SettingsDefaults.Spec("input_touch", Type.BOOL, true)
    ).associateBy { it.key }

    /** Everything a tablet may hold that must stay on it. */
    private val staysHere = mapOf<String, Any>(
        "connection_port" to "5000",
        "connection_allow" to "single",
        "connection_single_host" to "192.168.1.20",
        "connection_approved_hosts" to setOf("192.168.1.20"),
        "connection_mode" to "aoap",
        "device_name" to "Desk tablet",
        "device_id" to "00112233445566778899aabbccddeeff",
        "onboarding_done" to true,
        "hosts_seen" to "192.168.1.20\t5",
        "profile_sync_enabled" to false,
        "profile_timestamp_ms" to 5L,
        "profile_fingerprint" to 6L,
        "profile_received_schema" to 1,
        "profile_sync_last_kind" to "sent",
        "display_orientation" to "portrait",
        "display_hfr" to false,
        "decoder_low_latency" to false,
        "diagnostics_enabled" to false,
        "use_root_module" to true,
        "input_touch" to false,
        "pen_offset_x" to -4,
        "pen_margin_y" to 12,
        "sonarpen_session" to true,
        "macro_deck" to "[]",
        "action_menu_items" to "x"
    )

    @Test
    fun excludedKeysNeverLeave() {
        val stored = staysHere + mapOf("app_theme" to "dark", "kbd_full_width" to 80, "pen_hover" to false)
        val selected = SyncedSettings.select(stored, schema)
        for (key in staysHere.keys) assertFalse("$key left the tablet", selected.containsKey(key))
        assertEquals(
            setOf(
                "app_theme", "backdrop_enabled", "kbd_layout", "kbd_repeat_delay", "kbd_full_width",
                "pen_hover", "pen_macro_click", "macro_size"
            ),
            selected.keys
        )
        // And none of their values hide under another key.
        assertFalse(selected.values.any { it == "192.168.1.20" || it == "Desk tablet" || it == "5000" })
    }

    @Test
    fun valuesInEffectAreListedSoAResetTravelsToo() {
        val selected = SyncedSettings.select(mapOf("app_theme" to "dark", "pen_hover" to false), schema)
        assertEquals("dark", selected["app_theme"])
        assertEquals(false, selected["pen_hover"])
        // Unset settings go out with their default.
        assertEquals(true, selected["backdrop_enabled"])
        assertEquals(420, selected["kbd_repeat_delay"])
        assertEquals("", selected["pen_macro_click"])
        // A stored value of the wrong type is not trusted.
        assertEquals(420, SyncedSettings.select(mapOf("kbd_repeat_delay" to "soon"), schema)["kbd_repeat_delay"])
    }

    @Test
    fun aReceivedDocumentCannotTouchWhatIsNotSynced() {
        val incoming = staysHere.filterValues { it is Boolean || it is Int || it is String } +
            mapOf("app_theme" to "light", "kbd_overlay_height" to 40)
        val accepted = SyncedSettings.accept(incoming)
        assertEquals(setOf("app_theme", "kbd_overlay_height"), accepted.keys)

        val plan = SettingsProfile.plan(
            accepted,
            SyncedSettings.select(emptyMap<String, Any>(), schema),
            SyncedSettings.schema(schema).mapValues { it.value.type }
        )
        assertEquals(mapOf<String, Any>("app_theme" to "light", "kbd_overlay_height" to 40), plan.changes)
        assertFalse(SyncedSettings.schema(schema).keys.any { it.startsWith("connection_") })
    }

    @Test
    fun whichKeysAreSynced() {
        val synced = listOf(
            "app_theme", "backdrop_fade", "kbd_layout", "kbd_sticky_mods", "kbd_full_anchor",
            "kbd_overlay_opacity", "pen_pressure_curve", "pen_macro_swipe_up", "pen_side_button",
            "macro_size", "macro_hold_ms", "gesture_mode", "gesture_tap", "gesture_swipe3_up", "gesture_tap_ms",
            "gesture_direct_override", "gesture_palm_dp"
        )
        for (key in synced) assertTrue(key, SyncedSettings.isSynced(key))
        val local = listOf(
            "connection_port", "connection_approved_hosts", "device_name", "device_id", "onboarding_done",
            "display_keep_awake", "display_hfr", "decoder_low_latency", "pen_offset_y", "pen_margin_x",
            "sonarpen_pen_only", "profile_sync_enabled", "profile_timestamp_ms", "macro_deck",
            "input_pen", "input_touch"
        )
        for (key in local) assertFalse(key, SyncedSettings.isSynced(key))
        // The macro pad is not a setting but a change to it changes the profile.
        assertTrue(SyncedSettings.affectsProfile("macro_deck"))
        assertFalse(SyncedSettings.affectsProfile("connection_port"))
        assertFalse(SyncedSettings.affectsProfile("device_name"))
    }

    @Test
    fun aFrameTheSenderHasAtDefaultIsRemovedHere() {
        val stored = mapOf("kbd_full_width" to 80, "kbd_overlay_height" to 40, "kbd_layout" to "full")
        assertEquals(
            listOf("kbd_full_width"),
            SyncedSettings.staleFrameKeys(stored, mapOf("kbd_overlay_height" to 46, "kbd_layout" to "auto"))
        )
    }

    @Test
    fun syncBookkeepingIsNeverExported() {
        val exported = SettingsProfile.exportable(staysHere + mapOf("app_theme" to "dark"))
        val bookkeeping = listOf(
            "device_id", "hosts_seen", "profile_timestamp_ms", "profile_fingerprint",
            "profile_received_schema", "profile_sync_last_kind", "connection_approved_hosts", "macro_deck"
        )
        for (key in bookkeeping) assertFalse(key, exported.containsKey(key))
        assertEquals("dark", exported["app_theme"])
    }
}

class ProfileChunkTest {
    @Test
    fun aLargeDocumentTravelsInOrderedChunksAndComesBackWhole() {
        val document = ByteArray(3 * DeviceProtocol.PROFILE_CHUNK_BYTES + 123) { (it * 31 + 7).toByte() }
        val chunks = DeviceProtocol.chunks(9, document)
        assertEquals(4, chunks.size)
        assertEquals(listOf(0, 8192, 16384, 24576), chunks.map { it.offset })
        assertTrue(chunks.all { it.transferId == 9 && it.data.size in 1..DeviceProtocol.PROFILE_CHUNK_BYTES })
        assertEquals(123, chunks.last().data.size)

        val writer = SimplePacketWriter()
        val reader = SimplePacketReader()
        val whole = ByteArrayOutputStream()
        for (chunk in chunks) {
            val wire = writer.write(chunk)
            // Under the 9996-byte reference limit of one packet.
            assertTrue(wire.size <= 9 + DeviceProtocol.PROFILE_CHUNK_BYTES)
            val parsed = reader.read(wire) as Packet.ProfileChunk
            assertEquals(whole.size(), parsed.offset)
            whole.write(parsed.data)
        }
        assertArrayEquals(document, whole.toByteArray())
        assertEquals(DeviceProtocol.crc32(document), DeviceProtocol.crc32(whole.toByteArray()))
    }

    @Test
    fun aFlippedBitChangesTheChecksum() {
        val document = "theme=dusk\n".toByteArray()
        val damaged = document.copyOf().also { it[3] = (it[3].toInt() xor 1).toByte() }
        assertFalse(DeviceProtocol.crc32(document) == DeviceProtocol.crc32(damaged))
    }

    @Test
    fun edgeSizes() {
        assertTrue(DeviceProtocol.chunks(1, ByteArray(0)).isEmpty())
        assertEquals(1, DeviceProtocol.chunks(1, ByteArray(DeviceProtocol.PROFILE_CHUNK_BYTES)).size)
        assertEquals(2, DeviceProtocol.chunks(1, ByteArray(DeviceProtocol.PROFILE_CHUNK_BYTES + 1)).size)
    }
}

/** A tablet's settings, as `key=value` lines. Stands in for the preferences and the JSON. */
private class FakeSettings(vararg values: Pair<String, String>) : LocalProfile.Backend {
    val values = sortedMapOf(*values)
    var saved = LocalProfile.Saved()
    var applied = 0

    override val schemaVersion = 1

    override fun load() = saved

    override fun save(saved: LocalProfile.Saved) {
        this.saved = saved
    }

    override fun document(): ByteArray =
        values.entries.joinToString("") { "${it.key}=${it.value}\n" }.toByteArray()

    override fun customised(): Boolean = values.isNotEmpty()

    override fun apply(document: ByteArray, schemaVersion: Int): Boolean {
        val lines = String(document).lines().filter { it.isNotEmpty() }
        if (lines.any { '=' !in it }) return false
        values.clear()
        // A key this app does not know is skipped, as a real import skips it.
        for (line in lines) {
            val key = line.substringBefore('=')
            if (!key.startsWith("future_")) values[key] = line.substringAfter('=')
        }
        applied++
        return true
    }
}

class LocalProfileTest {
    private var clock = NOW

    private fun profile(settings: FakeSettings) = LocalProfile(settings) { clock }

    @Test
    fun anUntouchedTabletHasNoProfile() {
        val snapshot = profile(FakeSettings()).snapshot()
        assertEquals(0, snapshot.bytes.size)
        assertEquals(0L, snapshot.timestampMs)
        assertEquals(0L, snapshot.crc32)
    }

    @Test
    fun aSetupFromBeforeSyncIsOlderThanAnythingStamped() {
        val snapshot = profile(FakeSettings("theme" to "dusk")).snapshot()
        assertEquals(1L, snapshot.timestampMs)
        assertEquals("theme=dusk\n", String(snapshot.bytes))
    }

    @Test
    fun aChangeStampsTheProfileOnce() {
        val settings = FakeSettings("theme" to "dusk")
        val local = profile(settings)
        local.refresh()
        assertFalse(local.refresh())

        settings.values["theme"] = "day"
        assertTrue(local.refresh())
        assertEquals(NOW, local.timestampMs)
        clock += 5_000
        // Looking again without a change does not move the timestamp.
        assertFalse(local.refresh())
        assertEquals(NOW, local.timestampMs)

        // The timestamp never goes backwards, even when the clock does.
        clock = NOW - 60_000
        settings.values["theme"] = "night"
        assertTrue(local.refresh())
        assertEquals(NOW + 1, local.timestampMs)
    }

    @Test
    fun applyingAPushIsNotALocalChange() {
        val settings = FakeSettings("theme" to "day")
        val local = profile(settings)
        local.refresh()
        val pushed = "theme=dusk\n".toByteArray()

        assertTrue(local.adopt(1, NOW - 9_000, pushed))
        assertEquals("dusk", settings.values["theme"])
        // The preference listener fires for every key the push changed; none of it counts.
        assertFalse(local.refresh())
        assertFalse(local.refresh())
        assertEquals(NOW - 9_000, local.timestampMs)

        val snapshot = local.snapshot()
        assertEquals(NOW - 9_000, snapshot.timestampMs)
        assertArrayEquals(pushed, snapshot.bytes)
    }

    @Test
    fun whatWasReceivedIsOfferedBackAsItCame() {
        // The sender's app knows a setting this one does not; the document must not shrink.
        val settings = FakeSettings()
        val local = profile(settings)
        val pushed = "future_knob=7\ntheme=dusk\n".toByteArray()
        assertTrue(local.adopt(1, NOW, pushed))
        assertEquals(mapOf("theme" to "dusk"), settings.values.toMap())
        assertArrayEquals(pushed, local.snapshot().bytes)

        // Until something changes here: then it is this tablet's own document, stamped now.
        clock = NOW + 10_000
        settings.values["theme"] = "day"
        val changed = local.snapshot()
        assertEquals("theme=day\n", String(changed.bytes))
        assertEquals(NOW + 10_000, changed.timestampMs)
    }

    @Test
    fun aDocumentThatCannotBeReadChangesNothing() {
        val settings = FakeSettings("theme" to "day")
        val local = profile(settings)
        local.refresh()
        val before = local.timestampMs
        assertFalse(local.adopt(1, NOW, "not a profile".toByteArray()))
        assertEquals("day", settings.values["theme"])
        assertEquals(before, local.timestampMs)
    }

    @Test
    fun theHostsCappedTimestampIsAdoptedUnlessTheProfileMovedOn() {
        val settings = FakeSettings("theme" to "day")
        val local = profile(settings)
        local.refresh()
        clock = NOW + 400L * 24 * 60 * 60 * 1000
        settings.values["theme"] = "dusk"
        val offered = local.snapshot().timestampMs
        assertEquals(clock, offered)
        local.confirmStored(offered, NOW)
        assertEquals(NOW, local.timestampMs)
        assertFalse(local.refresh())

        // An ack for an older offer does not undo a newer change.
        local.confirmStored(offered, NOW - 1)
        assertEquals(NOW, local.timestampMs)
    }
}

/**
 * The host half, following `SyncSession` and `ProfileStore` in
 * `pc/src-tauri/src/profile_sync.rs`: the higher schema wins, then the later timestamp.
 */
private class FakeHost(var enabled: Boolean = true) {
    var schema = 1
    var timestampMs = 0L
    var blob: ByteArray? = null
    var revision = 0

    /** Acks the tablet sent, in order. */
    val acks = ArrayList<Packet.ProfileAck>()
    val offers = ArrayList<Packet.ProfileHeader>()
    var corruptNextPush = false
    var refuseUploads = false

    private var incoming: Pair<Packet.ProfileHeader, ByteArrayOutputStream>? = null
    private var nextTransferId = 0x80000000.toInt()

    fun store(timestampMs: Long, text: String, schema: Int = 1) {
        this.schema = schema
        this.timestampMs = timestampMs
        blob = text.toByteArray()
        revision++
    }

    val text: String?
        get() = blob?.let { String(it) }

    fun capabilities(): Packet = Packet.Capabilities(codecMask = 3, flags = 3)

    private fun ack(id: Int, status: Int, timestampMs: Long): Packet = Packet.ProfileAck(id, status, timestampMs)

    /** True: take the offer. False: the stored copy is newer. Null: the same profile. */
    private fun incomingIsNewer(header: Packet.ProfileHeader, timestampMs: Long): Boolean? {
        val held = blob
        return when {
            held == null && header.totalLen == 0 -> null
            held == null -> true
            header.totalLen == 0 -> false
            header.schemaVersion != schema -> header.schemaVersion > schema
            timestampMs != this.timestampMs -> timestampMs > this.timestampMs
            DeviceProtocol.crc32(held) == header.crc32 && held.size == header.totalLen -> null
            else -> true
        }
    }

    private fun clamp(timestampMs: Long) =
        if (timestampMs > NOW + 24L * 60 * 60 * 1000) NOW else timestampMs

    fun push(): List<Packet> {
        val held = blob
        if (!enabled || held == null) return emptyList()
        val id = nextTransferId
        nextTransferId = (nextTransferId + 1) or 0x80000000.toInt()
        val sent = held.copyOf()
        if (corruptNextPush) {
            corruptNextPush = false
            sent[0] = (sent[0].toInt() xor 0xFF).toByte()
        }
        val header = Packet.ProfileHeader(id, schema, 0, timestampMs, held.size, DeviceProtocol.crc32(held))
        return listOf<Packet>(Packet.ProfilePush(header)) + DeviceProtocol.chunks(id, sent)
    }

    fun request(): List<Packet> = if (enabled) listOf(Packet.ProfileRequest(0)) else emptyList()

    fun receive(packet: Packet): List<Packet> = when (packet) {
        is Packet.ProfileOffer -> onOffer(packet.header)
        is Packet.ProfileChunk -> onChunk(packet)
        is Packet.ProfileAck -> {
            acks.add(packet)
            emptyList()
        }
        else -> emptyList()
    }

    private fun onOffer(header: Packet.ProfileHeader): List<Packet> {
        offers.add(header)
        incoming = null
        if (!enabled) return listOf(ack(header.transferId, DeviceProtocol.ACK_SYNC_DISABLED, 0))
        if (header.totalLen > DeviceProtocol.MAX_PROFILE_BYTES) {
            return listOf(ack(header.transferId, DeviceProtocol.ACK_REJECTED, timestampMs))
        }
        return when (incomingIsNewer(header, clamp(header.timestampMs))) {
            null -> listOf(ack(header.transferId, DeviceProtocol.ACK_UP_TO_DATE, timestampMs))
            true -> {
                incoming = header to ByteArrayOutputStream()
                listOf(ack(header.transferId, DeviceProtocol.ACK_SEND, 0))
            }
            false -> listOf(ack(header.transferId, DeviceProtocol.ACK_NEWER_AVAILABLE, timestampMs)) + push()
        }
    }

    private fun onChunk(chunk: Packet.ProfileChunk): List<Packet> {
        val (header, data) = incoming ?: return emptyList()
        if (header.transferId != chunk.transferId) return emptyList()
        if (chunk.offset != data.size() || chunk.data.isEmpty() || data.size() + chunk.data.size > header.totalLen) {
            incoming = null
            return listOf(ack(chunk.transferId, DeviceProtocol.ACK_REJECTED, timestampMs))
        }
        assertTrue(chunk.data.size <= DeviceProtocol.PROFILE_CHUNK_BYTES)
        data.write(chunk.data)
        if (data.size() < header.totalLen) return emptyList()
        incoming = null
        val document = data.toByteArray()
        if (refuseUploads || DeviceProtocol.crc32(document) != header.crc32) {
            return listOf(ack(header.transferId, DeviceProtocol.ACK_REJECTED, timestampMs))
        }
        val stamp = clamp(header.timestampMs)
        schema = header.schemaVersion
        timestampMs = stamp
        blob = document
        revision++
        return listOf(ack(header.transferId, DeviceProtocol.ACK_STORED, stamp))
    }
}

/** One tablet: its settings, its profile and the sync session of one connection. */
private class Tablet(vararg values: Pair<String, String>, var syncOn: Boolean = true) {
    val settings = FakeSettings(*values)
    var clock = NOW
    val local = LocalProfile(settings) { clock }
    val states = ArrayList<State>()
    val problems = ArrayList<Problem>()
    val session = ProfileSyncSession(local, { syncOn }, supportedSchema = 1) { state, problem ->
        states.add(state)
        problem?.let { problems.add(it) }
    }

    /** Gives the tablet a profile last changed at [timestampMs]. */
    fun changedAt(timestampMs: Long) {
        local.refresh()
        settings.saved = LocalProfile.Saved(timestampMs, LocalProfile.fingerprint(settings.document()))
    }
}

class ProfileSyncSessionTest {
    private val writer = SimplePacketWriter()
    private val reader = SimplePacketReader()

    /** Every packet crosses as bytes, so the wire format is part of each scenario. */
    private fun wire(packets: List<Packet>): List<Packet> = packets.map { packet ->
        requireNotNull(reader.read(writer.write(packet))) { "unreadable $packet" }
    }

    /** Delivers packets back and forth until both sides are quiet. */
    private fun run(host: FakeHost, tablet: Tablet, toTablet: List<Packet>, toHost: List<Packet> = emptyList()) {
        var forTablet = wire(toTablet)
        var forHost = wire(toHost)
        for (round in 0 until 10_000) {
            if (forTablet.isEmpty() && forHost.isEmpty()) return
            val fromHost = ArrayList<Packet>()
            for (packet in forHost) fromHost.addAll(host.receive(packet))
            val fromTablet = ArrayList<Packet>()
            for (packet in forTablet + wire(fromHost)) fromTablet.addAll(tablet.session.onPacket(packet))
            forTablet = emptyList()
            forHost = wire(fromTablet)
        }
        throw AssertionError("the exchange did not settle")
    }

    /** The host's Capabilities arrive, as they do right after the handshake. */
    private fun connect(host: FakeHost, tablet: Tablet) = run(host, tablet, listOf(host.capabilities()))

    private fun statuses(host: FakeHost) = host.acks.map { it.status }

    @Test
    fun newerOnTheTabletIsUploaded() {
        val host = FakeHost().apply { store(NOW - 90_000, "theme=day\n") }
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW - 1_000) }
        connect(host, tablet)

        assertEquals("theme=dusk\n", host.text)
        assertEquals(NOW - 1_000, host.timestampMs)
        assertEquals(2, host.revision)
        assertEquals(listOf(State.CHECKING, State.SENDING, State.SENT), tablet.states)
        assertEquals(1, host.offers.size)
        // Tablet transfer ids never have the top bit.
        assertTrue(host.offers[0].transferId > 0)
        assertEquals(0, tablet.settings.applied)
    }

    @Test
    fun aHostWithoutAProfileTakesTheTablets() {
        val host = FakeHost()
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW - 5_000) }
        connect(host, tablet)
        assertEquals("theme=dusk\n", host.text)
        assertEquals(NOW - 5_000, host.timestampMs)
    }

    @Test
    fun newerOnTheHostIsAppliedAndNotEchoedBack() {
        val host = FakeHost().apply { store(NOW - 1_000, "theme=dusk\n") }
        val tablet = Tablet("theme" to "day").apply { changedAt(NOW - 90_000) }
        connect(host, tablet)

        assertEquals("dusk", tablet.settings.values["theme"])
        assertEquals(1, tablet.settings.applied)
        assertEquals(NOW - 1_000, tablet.local.timestampMs)
        assertEquals(listOf(DeviceProtocol.ACK_STORED), statuses(host))
        assertEquals(NOW - 1_000, host.acks[0].timestampMs)
        // The ack echoes the host's transfer id, top bit and all.
        assertTrue(host.acks[0].transferId < 0)
        assertEquals(listOf(State.CHECKING, State.RECEIVING, State.RECEIVING, State.RECEIVED), tablet.states)
        assertEquals(1, host.revision)

        // No ping-pong: applying it changed preferences, yet there is nothing new to offer.
        assertFalse(tablet.local.refresh())
        // Even an explicit offer only finds both sides the same; nothing is transferred.
        run(host, tablet, emptyList(), tablet.session.offer())
        assertEquals(2, host.offers.size)
        assertEquals(NOW - 1_000, host.offers[1].timestampMs)
        assertEquals(State.UP_TO_DATE, tablet.states.last())
        assertEquals(1, host.revision)
        assertEquals(1, tablet.settings.applied)
    }

    @Test
    fun aTabletWithoutAProfileReceivesTheStoredOne() {
        val host = FakeHost().apply { store(NOW, "theme=dusk\n") }
        val tablet = Tablet()
        connect(host, tablet)
        assertEquals(0, host.offers[0].totalLen)
        assertEquals("dusk", tablet.settings.values["theme"])
        assertEquals(NOW, tablet.local.timestampMs)
    }

    @Test
    fun upToDateTransfersNothing() {
        val host = FakeHost().apply { store(NOW, "theme=dusk\n") }
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW) }
        connect(host, tablet)
        assertEquals(listOf(State.CHECKING, State.UP_TO_DATE), tablet.states)
        assertEquals(1, host.revision)
        assertEquals(0, tablet.settings.applied)
        assertTrue(host.acks.isEmpty())
    }

    @Test
    fun twoEmptySidesHaveNothingToDo() {
        val host = FakeHost()
        val tablet = Tablet()
        connect(host, tablet)
        assertNull(host.blob)
        assertEquals(listOf(State.CHECKING, State.UP_TO_DATE), tablet.states)
    }

    @Test
    fun aLocalChangeDuringTheSessionIsOfferedAgain() {
        val host = FakeHost()
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW - 5_000) }
        connect(host, tablet)
        tablet.settings.values["theme"] = "night"
        assertTrue(tablet.local.refresh())
        run(host, tablet, emptyList(), tablet.session.offer())
        assertEquals("theme=night\n", host.text)
        assertEquals(NOW, host.timestampMs)
        assertEquals(listOf(1, 2), host.offers.map { it.transferId })
    }

    @Test
    fun syncOffOnTheTabletSendsNothingAndRefusesEverything() {
        val host = FakeHost().apply { store(NOW, "theme=dusk\n") }
        val tablet = Tablet("theme" to "day", syncOn = false).apply { changedAt(NOW + 5) }
        connect(host, tablet)
        assertTrue(host.offers.isEmpty())
        assertTrue(tablet.session.offer().isEmpty())

        run(host, tablet, host.push())
        assertEquals(listOf(DeviceProtocol.ACK_SYNC_DISABLED), statuses(host))
        assertEquals(0L, host.acks[0].timestampMs)
        assertEquals("day", tablet.settings.values["theme"])
        assertEquals(0, tablet.settings.applied)

        host.acks.clear()
        run(host, tablet, host.request())
        assertEquals(listOf(DeviceProtocol.ACK_SYNC_DISABLED), statuses(host))
        assertEquals(0, host.acks[0].transferId)
        assertEquals("theme=dusk\n", host.text)
        assertTrue(host.offers.isEmpty())
        assertTrue(tablet.states.isEmpty())
    }

    @Test
    fun syncOffOnTheHostIsShownAsSuch() {
        val host = FakeHost(enabled = false).apply { store(NOW, "theme=dusk\n") }
        val tablet = Tablet("theme" to "day").apply { changedAt(NOW + 5) }
        connect(host, tablet)
        assertEquals(listOf(State.CHECKING, State.HOST_DISABLED), tablet.states)
        assertEquals("theme=dusk\n", host.text)
        assertEquals("day", tablet.settings.values["theme"])
    }

    @Test
    fun anUploadTheHostRejectsIsReported() {
        val host = FakeHost().apply { refuseUploads = true }
        val tablet = Tablet("theme" to "day").apply { changedAt(NOW) }
        connect(host, tablet)
        assertNull(host.blob)
        assertEquals(listOf(State.CHECKING, State.SENDING, State.FAILED), tablet.states)
        assertEquals(listOf(Problem.HOST_REJECTED), tablet.problems)
        // The tablet keeps its own profile and its timestamp.
        assertEquals(NOW, tablet.local.timestampMs)
        assertEquals("day", tablet.settings.values["theme"])
    }

    @Test
    fun aDamagedPushIsRejectedAndNothingIsApplied() {
        val host = FakeHost().apply {
            store(NOW, "theme=dusk\n")
            corruptNextPush = true
        }
        val tablet = Tablet("theme" to "day").apply { changedAt(NOW - 50_000) }
        connect(host, tablet)
        assertEquals(listOf(DeviceProtocol.ACK_REJECTED), statuses(host))
        // The ack says what the tablet still holds.
        assertEquals(NOW - 50_000, host.acks[0].timestampMs)
        assertEquals("day", tablet.settings.values["theme"])
        assertEquals(0, tablet.settings.applied)
        assertEquals(listOf(Problem.CHECKSUM), tablet.problems)
        assertEquals(NOW - 50_000, tablet.local.timestampMs)
    }

    private fun pushHeader(document: ByteArray, schema: Int = 1, totalLen: Int = document.size) =
        Packet.ProfileHeader(HOST_TRANSFER, schema, 0, NOW, totalLen, DeviceProtocol.crc32(document))

    private fun rejected(tablet: Tablet, packets: List<Packet>): Packet.ProfileAck {
        val answers = wire(packets).flatMap { tablet.session.onPacket(it) }
        val ack = answers.single() as Packet.ProfileAck
        assertEquals(DeviceProtocol.ACK_REJECTED, ack.status)
        assertEquals(HOST_TRANSFER, ack.transferId)
        assertEquals(0, tablet.settings.applied)
        return ack
    }

    @Test
    fun outOfOrderChunksAbortTheTransfer() {
        val tablet = Tablet("theme" to "day")
        val document = "theme=dusk\n".toByteArray()
        rejected(
            tablet,
            listOf(
                Packet.ProfilePush(pushHeader(document)),
                Packet.ProfileChunk(HOST_TRANSFER, 4, document.copyOfRange(4, document.size))
            )
        )
        assertEquals(listOf(Problem.OUT_OF_ORDER), tablet.problems)
        // What follows of the dropped transfer is ignored without another ack.
        assertTrue(tablet.session.onPacket(Packet.ProfileChunk(HOST_TRANSFER, 0, document)).isEmpty())
        assertEquals("day", tablet.settings.values["theme"])
    }

    @Test
    fun moreDataThanAnnouncedIsRejected() {
        val tablet = Tablet()
        val document = "theme=dusk\n".toByteArray()
        rejected(
            tablet,
            listOf(
                Packet.ProfilePush(pushHeader(document, totalLen = 4)),
                Packet.ProfileChunk(HOST_TRANSFER, 0, document)
            )
        )
        assertEquals(listOf(Problem.OUT_OF_ORDER), tablet.problems)
    }

    @Test
    fun anOversizedPushIsRefusedBeforeAnyData() {
        val tablet = Tablet()
        val header = pushHeader(ByteArray(1), totalLen = DeviceProtocol.MAX_PROFILE_BYTES + 1)
        rejected(tablet, listOf(Packet.ProfilePush(header)))
        assertEquals(listOf(Problem.TOO_LARGE), tablet.problems)
    }

    @Test
    fun aNewerFormatIsRefused() {
        val tablet = Tablet("theme" to "day")
        val document = "theme=dusk\n".toByteArray()
        rejected(tablet, listOf(Packet.ProfilePush(pushHeader(document, schema = 2))))
        assertEquals(listOf(Problem.NEWER_FORMAT), tablet.problems)
    }

    @Test
    fun aPushThatIsNotAProfileIsRefused() {
        val tablet = Tablet("theme" to "day")
        val document = "not a profile".toByteArray()
        rejected(
            tablet,
            listOf(Packet.ProfilePush(pushHeader(document)), Packet.ProfileChunk(HOST_TRANSFER, 0, document))
        )
        assertEquals(listOf(Problem.INVALID), tablet.problems)
        assertEquals("day", tablet.settings.values["theme"])
    }

    @Test
    fun chunksOfAnotherTransferAreIgnored() {
        val tablet = Tablet()
        val document = "theme=dusk\n".toByteArray()
        assertTrue(tablet.session.onPacket(Packet.ProfilePush(pushHeader(document))).isEmpty())
        assertTrue(tablet.session.onPacket(Packet.ProfileChunk(0x80000099.toInt(), 0, document)).isEmpty())
        val answer = tablet.session.onPacket(Packet.ProfileChunk(HOST_TRANSFER, 0, document))
        val ack = answer.single() as Packet.ProfileAck
        assertEquals(DeviceProtocol.ACK_STORED, ack.status)
        assertEquals(NOW, ack.timestampMs)
    }

    @Test
    fun largeProfilesTravelInChunksBothWays() {
        val body = "x".repeat(3 * DeviceProtocol.PROFILE_CHUNK_BYTES + 123)
        val host = FakeHost()
        val source = Tablet("data" to body).apply { changedAt(NOW) }
        connect(host, source)
        assertEquals("data=$body\n", host.text)

        val target = Tablet()
        val push = host.push()
        // Header plus four chunks.
        assertEquals(5, push.size)
        run(host, target, push)
        assertEquals(body, target.settings.values["data"])
        assertEquals(DeviceProtocol.ACK_STORED, host.acks.last().status)
    }

    @Test
    fun theHostPushesWhenAnotherTabletStoredSomethingNewer() {
        val host = FakeHost()
        val first = Tablet("theme" to "old").apply { changedAt(NOW - 10_000) }
        connect(host, first)
        val second = Tablet("theme" to "new").apply { changedAt(NOW - 2_000) }
        connect(host, second)
        assertEquals("theme=new\n", host.text)

        run(host, first, host.push())
        assertEquals("new", first.settings.values["theme"])
        assertEquals(NOW - 2_000, first.local.timestampMs)
        assertFalse(first.local.refresh())
    }

    @Test
    fun syncNowOnTheHostAsksForAnOffer() {
        val host = FakeHost()
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW) }
        // No Capabilities seen: the request itself shows the host understands sync.
        assertTrue(tablet.session.offer().isEmpty())
        run(host, tablet, host.request())
        assertEquals("theme=dusk\n", host.text)
        assertTrue(tablet.session.hostSyncs)
    }

    @Test
    fun hostFlagsAreStickyAndTheOfferIsSentOnce() {
        val host = FakeHost()
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW) }
        // An older host: no flags, so nothing is offered.
        assertTrue(tablet.session.onPacket(Packet.Capabilities(3, 0)).isEmpty())
        assertFalse(tablet.session.hostSyncs)
        assertFalse(tablet.session.hostNames)

        assertTrue(tablet.session.onPacket(Packet.Capabilities(3, DeviceProtocol.CAP_FLAG_DEVICE_INFO)).isEmpty())
        assertTrue(tablet.session.hostNames)

        val offer = tablet.session.onPacket(Packet.Capabilities(3, DeviceProtocol.CAP_FLAG_PROFILE_SYNC))
        assertEquals(1, offer.size)
        assertTrue(offer[0] is Packet.ProfileOffer)
        // Sent again without the flags (the host repeats Capabilities): still advertised.
        assertTrue(tablet.session.onPacket(Packet.Capabilities(3, 0)).isEmpty())
        assertTrue(tablet.session.onPacket(host.capabilities()).isEmpty())
        assertTrue(tablet.session.hostSyncs && tablet.session.hostNames)
    }

    @Test
    fun aClockFarInTheFutureIsCappedByTheHost() {
        val host = FakeHost()
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW + 400L * 24 * 60 * 60 * 1000) }
        connect(host, tablet)
        assertEquals(NOW, host.timestampMs)
        // The tablet adopts the stored timestamp, so the next offer is "up to date".
        assertEquals(NOW, tablet.local.timestampMs)
        run(host, tablet, emptyList(), tablet.session.offer())
        assertEquals(State.UP_TO_DATE, tablet.states.last())
    }

    @Test
    fun acksForAnOlderOfferAreIgnored() {
        val tablet = Tablet("theme" to "dusk").apply { changedAt(NOW) }
        tablet.session.onPacket(Packet.Capabilities(3, 3))
        tablet.session.offer()
        // The first offer (id 1) was replaced by the second (id 2).
        assertTrue(tablet.session.onPacket(Packet.ProfileAck(1, DeviceProtocol.ACK_SEND, 0)).isEmpty())
        val chunks = tablet.session.onPacket(Packet.ProfileAck(2, DeviceProtocol.ACK_SEND, 0))
        assertEquals("theme=dusk\n", String((chunks.single() as Packet.ProfileChunk).data))
    }

    @Test
    fun switchingSyncOffDropsATransferInProgress() {
        val tablet = Tablet("theme" to "day")
        val document = "theme=dusk\n".toByteArray()
        tablet.session.onPacket(Packet.ProfilePush(pushHeader(document)))
        tablet.session.reset()
        assertTrue(tablet.session.onPacket(Packet.ProfileChunk(HOST_TRANSFER, 0, document)).isEmpty())
        assertEquals("day", tablet.settings.values["theme"])
    }
}

class KnownHostsTest {
    @Test
    fun remembersEachPcOnceNewestFirst() {
        var hosts = emptyList<KnownHosts.Host>()
        hosts = KnownHosts.record(hosts, "192.168.1.20", 100)
        hosts = KnownHosts.record(hosts, "192.168.1.30", 200)
        hosts = KnownHosts.record(hosts, "192.168.1.20", 300)
        assertEquals(
            listOf(KnownHosts.Host("192.168.1.20", 300), KnownHosts.Host("192.168.1.30", 200)),
            hosts
        )
        assertEquals(hosts, KnownHosts.decode(KnownHosts.encode(hosts)))
        // An address the socket could not name is not worth listing.
        assertEquals(hosts, KnownHosts.record(hosts, "?", 400))
    }

    @Test
    fun keepsAShortListAndSurvivesDamage() {
        var hosts = emptyList<KnownHosts.Host>()
        for (i in 1..20) hosts = KnownHosts.record(hosts, "10.0.0.$i", i.toLong())
        assertEquals(KnownHosts.MAX_HOSTS, hosts.size)
        assertEquals("10.0.0.20", hosts.first().address)
        assertTrue(KnownHosts.decode(null).isEmpty())
        assertEquals(
            listOf(KnownHosts.Host("10.0.0.1", 5)),
            KnownHosts.decode("garbage\n10.0.0.1\t5\n\t7\n10.0.0.2\tsoon")
        )
    }

    @Test
    fun theCableArrivesFromTheTabletItself() {
        assertTrue(KnownHosts.isLoopback("127.0.0.1"))
        assertTrue(KnownHosts.isLoopback("::1"))
        assertFalse(KnownHosts.isLoopback("192.168.1.20"))
    }
}
