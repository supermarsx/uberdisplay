package com.supermarsx.uberdisplay.sync

import com.supermarsx.uberdisplay.protocol.DeviceProtocol

/**
 * This tablet's copy of the synced profile: when it last changed and what to hand the host.
 *
 * A change is recognised by content, not by who wrote it: the profile's timestamp moves only
 * when the document differs from the one the timestamp was set for. That is what stops a
 * profile received from the host from being offered straight back as a new local change.
 *
 * While nothing has changed since a profile was received, the received bytes are offered
 * again as they came, so a tablet whose app writes the document a little differently does
 * not look like it holds a different profile.
 */
class LocalProfile(
    private val backend: Backend,
    private val now: () -> Long = { System.currentTimeMillis() }
) {
    /** What is kept between runs. */
    class Saved(
        /** Unix milliseconds of the last change; 0 while the tablet has no profile of its own. */
        val timestampMs: Long = 0,
        /** [fingerprint] of the local document [timestampMs] belongs to; null before first use. */
        val fingerprint: Long? = null,
        /** The document last received from the host, valid until the next local change. */
        val received: ByteArray? = null,
        val receivedSchema: Int = 0
    )

    interface Backend {
        fun load(): Saved
        fun save(saved: Saved)

        /** The synced settings as they are stored now, as one document. */
        fun document(): ByteArray

        /** Format version of [document]. */
        val schemaVersion: Int

        /** True when the user has changed a synced setting on this tablet. */
        fun customised(): Boolean

        /** Applies a received document. False when it is not a profile this app can read. */
        fun apply(document: ByteArray, schemaVersion: Int): Boolean
    }

    class Snapshot(val schemaVersion: Int, val timestampMs: Long, val bytes: ByteArray) {
        val crc32: Long = if (bytes.isEmpty()) 0 else DeviceProtocol.crc32(bytes)
    }

    val timestampMs: Long
        @Synchronized get() = backend.load().timestampMs

    /**
     * Looks at the settings as they are now. Returns true when they differ from the last
     * look, in which case the profile is stamped as changed now.
     */
    @Synchronized
    fun refresh(): Boolean {
        val saved = backend.load()
        val current = fingerprint(backend.document())
        if (saved.fingerprint == null) {
            // First run with sync. A setup made before sync existed is older than anything
            // the host can hold, but still worth offering when the host has nothing.
            val stamp = if (saved.timestampMs != 0L) saved.timestampMs else if (backend.customised()) 1L else 0L
            backend.save(Saved(stamp, current))
            return stamp != 0L
        }
        if (saved.fingerprint == current) return false
        backend.save(Saved(maxOf(now(), saved.timestampMs + 1), current))
        return true
    }

    /** What to offer the host. Empty bytes mean "this tablet has no profile yet". */
    @Synchronized
    fun snapshot(): Snapshot {
        refresh()
        val saved = backend.load()
        val received = saved.received
        return when {
            received != null -> Snapshot(saved.receivedSchema, saved.timestampMs, received)
            saved.timestampMs == 0L -> Snapshot(backend.schemaVersion, 0, ByteArray(0))
            else -> Snapshot(backend.schemaVersion, saved.timestampMs, backend.document())
        }
    }

    /**
     * Takes over a profile the host pushed, with the host's timestamp. Returns false, with
     * nothing changed, when the document cannot be applied.
     */
    @Synchronized
    fun adopt(schemaVersion: Int, timestampMs: Long, document: ByteArray): Boolean {
        if (!backend.apply(document, schemaVersion)) return false
        backend.save(Saved(timestampMs, fingerprint(backend.document()), document, schemaVersion))
        return true
    }

    /**
     * The host stored what was offered with [offeredMs] and holds it as [storedMs] (it caps a
     * timestamp that is far ahead of its clock). Ignored when the profile changed meanwhile.
     */
    @Synchronized
    fun confirmStored(offeredMs: Long, storedMs: Long) {
        val saved = backend.load()
        if (saved.timestampMs != offeredMs || storedMs == offeredMs || storedMs == 0L) return
        backend.save(Saved(storedMs, saved.fingerprint, saved.received, saved.receivedSchema))
    }

    companion object {
        /** Length and CRC-32 of a document in one number. */
        fun fingerprint(document: ByteArray): Long =
            (document.size.toLong() shl 32) or DeviceProtocol.crc32(document)
    }
}
