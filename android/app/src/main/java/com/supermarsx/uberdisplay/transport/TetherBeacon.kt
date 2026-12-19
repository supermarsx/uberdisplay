package com.supermarsx.uberdisplay.transport

/**
 * The USB tethering announcement (spec.md 7.3.2): how this device tells a PC on the other end
 * of the cable who it is and where it listens, so the PC can connect without anyone typing an
 * address. Only the pure encoding and the decision of when to announce live here;
 * [TetherBeaconService] does the sockets. No Android types.
 *
 * Over UDP port [PORT], bound to this device's tether address only:
 * - the PC sends a query (`UDTQ`, version 1) to this device's tether address, and gets an
 *   announcement back to the address and port it came from;
 * - this device also sends the announcement to the tether network's broadcast address every
 *   [INTERVAL_MS], for a PC that listens without asking.
 *
 * The tethered link is a private network between this device and the PC on the cable, so the
 * announcement runs whenever tethering is the USB path in use, even while network discovery
 * ("Announce this device on the network") is off. Nothing is sent on Wi-Fi or Ethernet.
 */
object TetherBeacon {
    const val PORT = 1446
    const val VERSION = 1
    const val INTERVAL_MS = 2_000L

    /** `UDTA`: an announcement, device to PC. */
    val MAGIC_ANNOUNCE = byteArrayOf(0x55, 0x44, 0x54, 0x41)

    /** `UDTQ`: a query, PC to device. */
    val MAGIC_QUERY = byteArrayOf(0x55, 0x44, 0x54, 0x51)

    /** Announcement flag bit 0: the TCP listener accepts connections now. */
    const val FLAG_LISTENING = 0x01

    const val HEADER_BYTES = 27
    const val MAX_NAME_BYTES = 63
    const val QUERY_BYTES = 8

    /**
     * The announcement: `UDTA`, version, flags, TCP port (u16 LE), handshake version (u16 LE),
     * the 16-byte device id, then the name as one length byte and at most 63 bytes of UTF-8.
     */
    fun encodeAnnouncement(deviceId: ByteArray, port: Int, proto: Int, listening: Boolean, name: String): ByteArray {
        require(deviceId.size == 16) { "deviceId must be 16 bytes" }
        require(port in 1..65535) { "port out of range" }
        val nameBytes = Discovery.clip(Discovery.clean(name), MAX_NAME_BYTES).toByteArray(Charsets.UTF_8)
        val out = ByteArray(HEADER_BYTES + nameBytes.size)
        MAGIC_ANNOUNCE.copyInto(out, 0)
        out[4] = VERSION.toByte()
        out[5] = (if (listening) FLAG_LISTENING else 0).toByte()
        out[6] = (port and 0xFF).toByte()
        out[7] = (port shr 8 and 0xFF).toByte()
        out[8] = (proto and 0xFF).toByte()
        out[9] = (proto shr 8 and 0xFF).toByte()
        deviceId.copyInto(out, 10)
        out[26] = nameBytes.size.toByte()
        nameBytes.copyInto(out, HEADER_BYTES)
        return out
    }

    /** The query a PC sends: `UDTQ`, version 1, three reserved zero bytes. */
    fun encodeQuery(): ByteArray = ByteArray(QUERY_BYTES).also {
        MAGIC_QUERY.copyInto(it, 0)
        it[4] = VERSION.toByte()
    }

    /**
     * Whether [length] bytes of [data] are a query this device answers: the magic and version
     * 1. Reserved and later bytes are ignored; anything shorter or different is not a query.
     */
    fun isQuery(data: ByteArray, length: Int): Boolean {
        if (length < QUERY_BYTES || length > data.size) return false
        for (i in 0 until 4) if (data[i] != MAGIC_QUERY[i]) return false
        return data[4].toInt() == VERSION
    }

    /** What to announce, or null for nothing. Two that differ need the socket set up again. */
    data class Wanted(
        /** This device's IPv4 address on the tether interface; the socket is bound to it. */
        val address: String,
        /** The tether network's broadcast address, when the system gave one. */
        val broadcast: String?,
        val port: Int
    )

    /**
     * Announce while USB tethering is a path in use ([ConnectionSettings.usbTether]: USB with
     * Automatic or Tethering), a tether interface is up and the TCP listener runs. Wi-Fi
     * discovery being off does not matter: the tethered link reaches only the PC on the cable.
     */
    fun wanted(settings: ConnectionSettings, tether: UsbTether.Active?, listening: Boolean, port: Int): Wanted? {
        if (!settings.usbTether || tether == null || !listening || port !in 1..65535) return null
        if (!ConnectionSettings.isIpv4(tether.address)) return null
        return Wanted(tether.address, tether.broadcast?.takeIf { ConnectionSettings.isIpv4(it) }, port)
    }
}
