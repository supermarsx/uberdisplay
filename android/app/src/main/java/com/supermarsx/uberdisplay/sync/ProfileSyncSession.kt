package com.supermarsx.uberdisplay.sync

import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import java.io.ByteArrayOutputStream

/**
 * The tablet half of profile sync for one connection (spec 7.5). It only turns packets into
 * packets, so the whole exchange runs in a unit test against a fake host.
 *
 * - The tablet offers its profile once the host has advertised sync, and again when the
 *   profile changes or the host asks.
 * - The host answers `SEND` (the chunks follow), `UP_TO_DATE`, `NEWER_AVAILABLE` (a push
 *   follows), `SYNC_DISABLED` or `REJECTED`.
 * - A push is checked for size, order and CRC-32, applied, and answered with `STORED`.
 * - With sync off on the tablet nothing is offered and pushes and requests are answered with
 *   `SYNC_DISABLED`.
 */
class ProfileSyncSession(
    private val profile: LocalProfile,
    private val enabled: () -> Boolean,
    /** Highest document format this app can apply. */
    private val supportedSchema: Int,
    private val report: (State, Problem?) -> Unit = { _, _ -> }
) {
    enum class State {
        /** An offer is out and the host has not answered yet. */
        CHECKING,
        SENDING,
        RECEIVING,

        /** Both sides already held the same profile. */
        UP_TO_DATE,

        /** The host stored this tablet's profile. */
        SENT,

        /** A profile from the host was applied here. */
        RECEIVED,

        /** Sync with this tablet is switched off on the PC. */
        HOST_DISABLED,
        FAILED
    }

    enum class Problem { HOST_REJECTED, TOO_LARGE, NEWER_FORMAT, OUT_OF_ORDER, CHECKSUM, INVALID }

    private class Offered(val transferId: Int, val snapshot: LocalProfile.Snapshot)

    private class Receiving(val header: Packet.ProfileHeader) {
        val data = ByteArrayOutputStream(header.totalLen)
    }

    /** Every flag the host advertised on this connection; flags are never taken back. */
    var hostFlags = 0
        private set

    val hostSyncs: Boolean
        get() = hostFlags and DeviceProtocol.CAP_FLAG_PROFILE_SYNC != 0

    val hostNames: Boolean
        get() = hostFlags and DeviceProtocol.CAP_FLAG_DEVICE_INFO != 0

    // The host uses ids with the top bit set, the tablet ids without; 0 is "no transfer".
    private var nextTransferId = 1
    private var offered: Offered? = null
    private var receiving: Receiving? = null

    /** The host's `Capabilities`. Offers the profile the first time sync is advertised. */
    @Synchronized
    fun onHostCapabilities(flags: Int): List<Packet> {
        val before = hostSyncs
        hostFlags = hostFlags or flags
        return if (!before && hostSyncs) offer() else emptyList()
    }

    /** Offers the profile as it is now. Nothing when sync is off here or the host lacks it. */
    @Synchronized
    fun offer(): List<Packet> {
        if (!hostSyncs || !enabled()) return emptyList()
        val snapshot = profile.snapshot()
        val transferId = nextTransferId
        nextTransferId = if (nextTransferId == Int.MAX_VALUE) 1 else nextTransferId + 1
        offered = Offered(transferId, snapshot)
        report(State.CHECKING, null)
        return listOf(
            Packet.ProfileOffer(
                Packet.ProfileHeader(
                    transferId = transferId,
                    schemaVersion = snapshot.schemaVersion,
                    timestampMs = snapshot.timestampMs,
                    totalLen = snapshot.bytes.size,
                    crc32 = snapshot.crc32
                )
            )
        )
    }

    /** Drops any transfer in progress, for when sync is switched off. */
    @Synchronized
    fun reset() {
        offered = null
        receiving = null
    }

    /** Handles one host packet and returns what to answer, in order. */
    @Synchronized
    fun onPacket(packet: Packet): List<Packet> = when (packet) {
        is Packet.Capabilities -> onHostCapabilities(packet.flags)
        is Packet.ProfileAck -> onAck(packet)
        is Packet.ProfilePush -> onPush(packet.header)
        is Packet.ProfileChunk -> onChunk(packet)
        is Packet.ProfileRequest -> onRequest()
        else -> emptyList()
    }

    private fun onAck(ack: Packet.ProfileAck): List<Packet> {
        val current = offered
        if (ack.status == DeviceProtocol.ACK_SYNC_DISABLED) {
            if (current != null) {
                offered = null
                report(State.HOST_DISABLED, null)
            }
            return emptyList()
        }
        if (current == null || current.transferId != ack.transferId) return emptyList()
        when (ack.status) {
            DeviceProtocol.ACK_SEND -> {
                report(State.SENDING, null)
                // Exactly the bytes the offer's length and checksum were made from.
                return DeviceProtocol.chunks(current.transferId, current.snapshot.bytes)
            }
            DeviceProtocol.ACK_STORED -> {
                offered = null
                profile.confirmStored(current.snapshot.timestampMs, ack.timestampMs)
                report(State.SENT, null)
            }
            DeviceProtocol.ACK_UP_TO_DATE -> {
                offered = null
                report(State.UP_TO_DATE, null)
            }
            DeviceProtocol.ACK_NEWER_AVAILABLE -> {
                // The push with the host's copy follows.
                offered = null
                report(State.RECEIVING, null)
            }
            DeviceProtocol.ACK_REJECTED -> {
                offered = null
                report(State.FAILED, Problem.HOST_REJECTED)
            }
        }
        return emptyList()
    }

    private fun ack(transferId: Int, status: Int, timestampMs: Long) =
        listOf<Packet>(Packet.ProfileAck(transferId, status, timestampMs))

    private fun refuse(transferId: Int, problem: Problem): List<Packet> {
        receiving = null
        report(State.FAILED, problem)
        return ack(transferId, DeviceProtocol.ACK_REJECTED, profile.timestampMs)
    }

    private fun onPush(header: Packet.ProfileHeader): List<Packet> {
        receiving = null
        if (!enabled()) return ack(header.transferId, DeviceProtocol.ACK_SYNC_DISABLED, 0)
        // A length with the top bit set reads as negative here and is far too large anyway.
        if (header.totalLen <= 0 || header.totalLen > DeviceProtocol.MAX_PROFILE_BYTES) {
            return refuse(header.transferId, Problem.TOO_LARGE)
        }
        if (header.schemaVersion > supportedSchema) {
            return refuse(header.transferId, Problem.NEWER_FORMAT)
        }
        receiving = Receiving(header)
        report(State.RECEIVING, null)
        return emptyList()
    }

    private fun onChunk(chunk: Packet.ProfileChunk): List<Packet> {
        // A chunk of a transfer that was refused or dropped; the ack already said so.
        val incoming = receiving ?: return emptyList()
        val header = incoming.header
        if (header.transferId != chunk.transferId) return emptyList()
        val have = incoming.data.size()
        if (chunk.offset != have || chunk.data.isEmpty() || have + chunk.data.size > header.totalLen) {
            return refuse(header.transferId, Problem.OUT_OF_ORDER)
        }
        incoming.data.write(chunk.data, 0, chunk.data.size)
        if (incoming.data.size() < header.totalLen) return emptyList()

        receiving = null
        val document = incoming.data.toByteArray()
        if (DeviceProtocol.crc32(document) != header.crc32) {
            return refuse(header.transferId, Problem.CHECKSUM)
        }
        if (!profile.adopt(header.schemaVersion, header.timestampMs, document)) {
            return refuse(header.transferId, Problem.INVALID)
        }
        // Whatever was on offer has just been replaced.
        offered = null
        report(State.RECEIVED, null)
        return ack(header.transferId, DeviceProtocol.ACK_STORED, header.timestampMs)
    }

    private fun onRequest(): List<Packet> {
        if (!enabled()) return ack(0, DeviceProtocol.ACK_SYNC_DISABLED, 0)
        // A host that asks understands sync, whatever its Capabilities said.
        hostFlags = hostFlags or DeviceProtocol.CAP_FLAG_PROFILE_SYNC
        return offer()
    }
}
