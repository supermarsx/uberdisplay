package com.supermarsx.uberdisplay.transport

import android.content.SharedPreferences

/**
 * Every PC this device remembers: the ones that connected, the ones the user allowed or
 * blocked, and the ones paired by QR code. It is stored where [KnownHosts] always kept its
 * list (`hosts_seen`), in a richer format; the old `address<TAB>time` lines are read as they
 * are. The approved set of the Connection settings (`connection_approved_hosts`) is kept as
 * a mirror of the allowed addresses, so both say the same thing.
 *
 * The protocol carries no host name or id. A host is therefore recognised by its address
 * (or by "this cable" on USB); name and id are only known for a host paired by QR code.
 */
object HostRegistry {
    data class Record(
        /** Stable handle for the actions on this record: `id:<hostId>` once paired, else the address. */
        val key: String,
        val hostId: String?,
        /** The name the host gave at pairing. */
        val name: String?,
        /** The name the user gave on this device; shown instead of [name]. */
        val label: String?,
        /** Empty for a paired host that has not connected yet. */
        val lastAddress: String,
        /** One of the `ROUTE_` values, or empty when not known. */
        val route: String,
        /** 0 when the host has not connected yet. */
        val firstConnectedMs: Long,
        val lastConnectedMs: Long,
        val approval: String /* "allowed" | "blocked" | "ask" */,
        val paired: Boolean
    )

    const val KEY = KnownHosts.KEY

    const val APPROVAL_ALLOWED = "allowed"
    const val APPROVAL_BLOCKED = "blocked"
    const val APPROVAL_ASK = "ask"

    const val ROUTE_WIFI = "wifi"
    const val ROUTE_ETHERNET = "ethernet"

    /** A network connection whose interface is neither Wi-Fi nor Ethernet, or is not known. */
    const val ROUTE_NETWORK = "network"
    const val ROUTE_USB_ADB = "usb-adb"
    const val ROUTE_USB_TETHER = "usb-tether"
    const val ROUTE_USB_DIRECT = "usb-direct"

    /** Hosts the user never allowed, blocked, paired or named are dropped beyond this many. */
    const val MAX_HOSTS = 32

    /** Nothing is kept beyond this many, whatever it is. */
    const val HARD_LIMIT = 128

    private const val HEADER = "v2"
    private const val ID_PREFIX = "id:"
    private const val FIELDS = 10

    // region pure logic

    fun approval(value: String?): String = when (value) {
        APPROVAL_ALLOWED, APPROVAL_BLOCKED -> value
        else -> APPROVAL_ASK
    }

    /** The route of a connection that arrived on a [kind] interface of the TCP listener. */
    fun routeOf(kind: HostPolicy.NetKind): String = when (kind) {
        HostPolicy.NetKind.LOOPBACK -> ROUTE_USB_ADB
        HostPolicy.NetKind.USB -> ROUTE_USB_TETHER
        HostPolicy.NetKind.WIFI -> ROUTE_WIFI
        HostPolicy.NetKind.ETHERNET -> ROUTE_ETHERNET
        HostPolicy.NetKind.OTHER -> ROUTE_NETWORK
    }

    /** The route when only the address is known, as for hosts recorded by earlier versions. */
    fun guessRoute(address: String): String = when {
        address == KnownHosts.USB_ACCESSORY -> ROUTE_USB_DIRECT
        KnownHosts.isLoopback(address) -> ROUTE_USB_ADB
        address.isBlank() -> ""
        else -> ROUTE_NETWORK
    }

    fun isUsbRoute(route: String): Boolean =
        route == ROUTE_USB_ADB || route == ROUTE_USB_TETHER || route == ROUTE_USB_DIRECT

    /** The name to show for [record], or null when only its address is known. */
    fun displayName(record: Record): String? =
        record.label?.takeIf { it.isNotBlank() } ?: record.name?.takeIf { it.isNotBlank() }

    private fun escape(text: String?): String {
        if (text.isNullOrEmpty()) return ""
        val out = StringBuilder(text.length + 4)
        for (c in text) {
            when (c) {
                '\\' -> out.append("\\\\")
                '\t' -> out.append("\\t")
                '\n' -> out.append("\\n")
                '\r' -> out.append("\\r")
                else -> out.append(c)
            }
        }
        return out.toString()
    }

    private fun unescape(text: String): String {
        if (text.indexOf('\\') < 0) return text
        val out = StringBuilder(text.length)
        var i = 0
        while (i < text.length) {
            val c = text[i]
            if (c == '\\' && i + 1 < text.length) {
                when (text[i + 1]) {
                    't' -> out.append('\t')
                    'n' -> out.append('\n')
                    'r' -> out.append('\r')
                    else -> out.append(text[i + 1])
                }
                i += 2
            } else {
                out.append(c)
                i += 1
            }
        }
        return out.toString()
    }

    /**
     * A `v2` line, then one host per line: key, host id, name, label, last address, route,
     * first and last connection in milliseconds, approval, paired (`1`/`0`), separated by
     * tabs. Tabs, line breaks and backslashes inside a field are written `\t`, `\n`, `\r`
     * and `\\`.
     */
    fun encode(records: List<Record>): String =
        (listOf(HEADER) + records.map { r ->
            listOf(
                escape(r.key), escape(r.hostId), escape(r.name), escape(r.label),
                escape(r.lastAddress), escape(r.route),
                r.firstConnectedMs.toString(), r.lastConnectedMs.toString(),
                approval(r.approval), if (r.paired) "1" else "0"
            ).joinToString("\t")
        }).joinToString("\n")

    /**
     * Reads what [encode] wrote, or the list of an earlier version (`address<TAB>time`, one
     * per line): each of those becomes a host that is neither allowed nor blocked, with the
     * one known time as both first and last connection. Lines that do not fit are dropped.
     */
    fun decode(raw: String?): List<Record> {
        val text = raw.orEmpty()
        val lines = text.lines()
        if (lines.firstOrNull() != HEADER) {
            return KnownHosts.decode(text).map { host ->
                Record(
                    key = host.address, hostId = null, name = null, label = null,
                    lastAddress = host.address, route = guessRoute(host.address),
                    firstConnectedMs = host.lastConnectedMs, lastConnectedMs = host.lastConnectedMs,
                    approval = APPROVAL_ASK, paired = false
                )
            }
        }
        val seen = HashSet<String>()
        return lines.drop(1).mapNotNull { line ->
            val parts = line.split('\t')
            if (parts.size < FIELDS) return@mapNotNull null
            val key = unescape(parts[0])
            val first = parts[6].toLongOrNull()
            val last = parts[7].toLongOrNull()
            if (key.isBlank() || first == null || last == null || !seen.add(key)) return@mapNotNull null
            Record(
                key = key,
                hostId = unescape(parts[1]).ifEmpty { null },
                name = unescape(parts[2]).ifEmpty { null },
                label = unescape(parts[3]).ifEmpty { null },
                lastAddress = unescape(parts[4]),
                route = unescape(parts[5]),
                firstConnectedMs = first,
                lastConnectedMs = last,
                approval = approval(parts[8]),
                paired = parts[9] == "1"
            )
        }
    }

    /**
     * Brings [records] in line with the approved set of the Connection settings, which other
     * code (and earlier versions) may have changed on its own: an address in the set is
     * allowed unless it is blocked, and an allowed address missing from the set is no longer
     * allowed. A host without an address has nothing in the set and is left alone.
     */
    fun reconcile(records: List<Record>, approvedAddresses: Set<String>): List<Record> {
        val out = records.map { r ->
            when {
                r.lastAddress.isBlank() || r.approval == APPROVAL_BLOCKED -> r
                r.lastAddress in approvedAddresses -> r.copy(approval = APPROVAL_ALLOWED)
                r.approval == APPROVAL_ALLOWED -> r.copy(approval = APPROVAL_ASK)
                else -> r
            }
        }
        val known = out.map { it.lastAddress }.toSet()
        val added = approvedAddresses.filter { it.isNotBlank() && it !in known }.sorted().map { address ->
            Record(
                key = address, hostId = null, name = null, label = null, lastAddress = address,
                route = guessRoute(address), firstConnectedMs = 0, lastConnectedMs = 0,
                approval = APPROVAL_ALLOWED, paired = false
            )
        }
        return sorted(out + added)
    }

    private fun sorted(records: List<Record>): List<Record> =
        records.sortedByDescending { it.lastConnectedMs }

    private fun plain(record: Record): Boolean =
        record.approval == APPROVAL_ASK && !record.paired && record.label.isNullOrBlank()

    /** Newest first; beyond [MAX_HOSTS] the oldest hosts nobody decided anything about go. */
    private fun trim(records: List<Record>): List<Record> {
        var out = sorted(records)
        var excess = out.size - MAX_HOSTS
        if (excess > 0) {
            val drop = out.asReversed().filter(::plain).take(excess).map { it.key }.toSet()
            out = out.filter { it.key !in drop }
        }
        return out.take(HARD_LIMIT)
    }

    /** The record of the host at [address], a paired one first; null when there is none. */
    fun find(records: List<Record>, address: String): Record? {
        if (address.isBlank() || address == "?") return null
        val matches = records.filter { it.lastAddress == address }
        return matches.firstOrNull { it.paired } ?: matches.firstOrNull()
    }

    /** [records] after a host connected from [address] over [route] at [nowMs]. */
    fun connected(records: List<Record>, address: String, route: String, nowMs: Long): List<Record> {
        if (address.isBlank() || address == "?") return records
        val known = find(records, address)
        val usedRoute = route.ifEmpty { known?.route?.takeIf { it.isNotEmpty() } ?: guessRoute(address) }
        val updated = known?.copy(
            route = usedRoute,
            firstConnectedMs = if (known.firstConnectedMs > 0) known.firstConnectedMs else nowMs,
            lastConnectedMs = nowMs
        ) ?: Record(
            key = address, hostId = null, name = null, label = null, lastAddress = address,
            route = usedRoute, firstConnectedMs = nowMs, lastConnectedMs = nowMs,
            approval = APPROVAL_ASK, paired = false
        )
        return trim(records.filter { it.key != updated.key } + updated)
    }

    /**
     * [records] after a QR pairing with the host [hostId]: its record is created, or the
     * one with that id (else the unpaired one at [address]) is updated, and it is allowed
     * and paired. The label, the first connection and the route already known are kept.
     */
    fun paired(
        records: List<Record>,
        hostId: String,
        hostName: String,
        address: String?,
        nowMs: Long
    ): List<Record> {
        val id = hostId.trim()
        if (id.isEmpty()) return records
        val at = address?.trim().orEmpty().let { if (it == "?") "" else it }
        val byId = records.firstOrNull { it.hostId == id }
        val byAddress = if (at.isEmpty()) null else {
            records.firstOrNull { it.hostId == null && it.lastAddress == at }
        }
        val old = listOfNotNull(byId, byAddress)
        val lastAddress = at.ifEmpty { byId?.lastAddress.orEmpty() }
        val merged = Record(
            key = ID_PREFIX + id,
            hostId = id,
            name = hostName.trim().ifEmpty { byId?.name },
            label = old.firstNotNullOfOrNull { it.label?.takeIf(String::isNotBlank) },
            lastAddress = lastAddress,
            route = (if (at.isEmpty()) byId?.route else (byAddress ?: byId?.takeIf { it.lastAddress == at })?.route)
                ?.takeIf { it.isNotEmpty() } ?: guessRoute(lastAddress),
            firstConnectedMs = old.map { it.firstConnectedMs }.filter { it > 0 }.minOrNull() ?: nowMs,
            lastConnectedMs = maxOf(nowMs, old.maxOfOrNull { it.lastConnectedMs } ?: 0),
            approval = APPROVAL_ALLOWED,
            paired = true
        )
        val gone = old.map { it.key }.toSet() + merged.key
        return trim(records.filter { it.key !in gone } + merged)
    }

    /**
     * [records] after the PC connected from [address] said who it is (`HostInfo`). The
     * PC is kept under its id from then on. An entry that was kept under this address
     * with no id (the same PC before it could say its name) is merged into it: its
     * label, approval and first-connected time carry over. A local label always stays.
     */
    fun identified(
        records: List<Record>,
        hostId: String,
        hostName: String,
        address: String,
        route: String,
        nowMs: Long
    ): List<Record> {
        val id = hostId.trim().lowercase()
        if (id.length != 32 || id.any { it !in "0123456789abcdef" } || id.all { it == '0' }) return records
        val at = address.trim().let { if (it == "?") "" else it }
        val byId = records.firstOrNull { it.hostId == id }
        val byAddress = if (at.isEmpty()) null else {
            records.firstOrNull { it.hostId == null && it.lastAddress == at }
        }
        val old = listOfNotNull(byId, byAddress)
        val lastAddress = at.ifEmpty { byId?.lastAddress.orEmpty() }
        val merged = Record(
            key = ID_PREFIX + id,
            hostId = id,
            name = hostName.trim().ifEmpty { byId?.name },
            label = old.firstNotNullOfOrNull { it.label?.takeIf(String::isNotBlank) },
            lastAddress = lastAddress,
            route = route.ifEmpty { old.firstNotNullOfOrNull { it.route.takeIf(String::isNotEmpty) } ?: guessRoute(lastAddress) },
            firstConnectedMs = old.map { it.firstConnectedMs }.filter { it > 0 }.minOrNull() ?: nowMs,
            lastConnectedMs = maxOf(nowMs, old.maxOfOrNull { it.lastConnectedMs } ?: 0),
            // What was decided for the id wins; else what was decided for the address.
            approval = byId?.approval ?: byAddress?.approval ?: APPROVAL_ASK,
            paired = byId?.paired ?: false
        )
        val gone = old.map { it.key }.toSet() + merged.key
        return trim(records.filter { it.key !in gone } + merged)
    }

    /** The record of the PC with [hostId], if it is remembered. */
    fun findById(records: List<Record>, hostId: String): Record? =
        if (hostId.isEmpty()) null else records.firstOrNull { it.hostId == hostId }

    fun withApproval(records: List<Record>, key: String, approval: String): List<Record> =
        records.map { if (it.key == key) it.copy(approval = approval(approval)) else it }

    /** Allows the host at [address], adding it when it is not known yet. */
    fun withAddressAllowed(records: List<Record>, address: String): List<Record> {
        if (address.isBlank() || address == "?") return records
        val known = find(records, address)
            ?: return reconcile(records, allowedAddresses(records) + address)
        return withApproval(records, known.key, APPROVAL_ALLOWED)
    }

    /** A blank [label] removes the user's own name for the host. */
    fun withLabel(records: List<Record>, key: String, label: String?): List<Record> {
        val clean = label?.replace(Regex("\\s+"), " ")?.trim()?.take(MAX_LABEL_CHARS)?.ifEmpty { null }
        return records.map { if (it.key == key) it.copy(label = clean) else it }
    }

    fun without(records: List<Record>, key: String): List<Record> = records.filter { it.key != key }

    /** The PC stays, with its name and its allow or block choice; only "paired" goes. */
    fun withoutPairing(records: List<Record>, key: String): List<Record> =
        records.map { if (it.key == key) it.copy(paired = false) else it }

    /**
     * Whether profile sync is switched off for the PC connected now. [off] holds record
     * keys: `id:<hostId>` for a PC that said who it is, else its address. A PC that has
     * not said who it is yet is matched by its address.
     */
    fun syncOff(off: Set<String>, hostId: String, address: String): Boolean =
        (hostId.isNotEmpty() && (ID_PREFIX + hostId) in off) ||
            (address.isNotBlank() && address != "?" && address in off)

    /** [off] after profile sync was switched [on] or off for the record [key]. */
    fun withSync(off: Set<String>, key: String, on: Boolean): Set<String> =
        if (on) off - key else off + key

    /** What the "only PCs I approve" setting lets in. */
    fun allowedAddresses(records: List<Record>): Set<String> =
        records.filter { it.approval == APPROVAL_ALLOWED && it.lastAddress.isNotBlank() }
            .map { it.lastAddress }.toSet()

    /** Turned away whatever the "who can connect" setting says. */
    fun blockedAddresses(records: List<Record>): Set<String> =
        records.filter { it.approval == APPROVAL_BLOCKED && it.lastAddress.isNotBlank() }
            .map { it.lastAddress }.toSet()

    const val MAX_LABEL_CHARS = 60

    // endregion

    // region storage

    private val lock = Any()

    /** Every remembered host, most recently connected first. */
    fun load(prefs: SharedPreferences): List<Record> = reconcile(
        decode(prefs.getString(KEY, null)),
        prefs.getStringSet(ConnectionSettings.KEY_APPROVED, emptySet()).orEmpty()
    )

    private fun update(prefs: SharedPreferences, change: (List<Record>) -> List<Record>) {
        synchronized(lock) {
            val records = change(load(prefs))
            prefs.edit()
                .putString(KEY, encode(records))
                .putStringSet(ConnectionSettings.KEY_APPROVED, allowedAddresses(records))
                .apply()
        }
    }

    /** Called after a successful QR pairing: creates or updates the host, approval = allowed, paired = true. */
    fun markPaired(prefs: SharedPreferences, hostId: String, hostName: String, address: String?, nowMs: Long) {
        update(prefs) { paired(it, hostId, hostName, address, nowMs) }
    }

    /** Called when the connected PC sent `HostInfo`, on any transport. */
    fun identify(prefs: SharedPreferences, hostId: String, hostName: String, address: String, route: String, nowMs: Long) {
        update(prefs) { identified(it, hostId, hostName, address, route, nowMs) }
    }

    /** Called when a host session opens, on any transport. */
    fun recordConnection(prefs: SharedPreferences, address: String, route: String, nowMs: Long) {
        update(prefs) { connected(it, address, route, nowMs) }
    }

    /** [approval] is `allowed`, `blocked` or `ask`. */
    fun setApproval(prefs: SharedPreferences, key: String, approval: String) {
        update(prefs) { withApproval(it, key, approval) }
    }

    /** "Always allow" from the question shown when an unknown PC connects. */
    fun allowAddress(prefs: SharedPreferences, address: String) {
        update(prefs) { withAddressAllowed(it, address) }
    }

    fun setLabel(prefs: SharedPreferences, key: String, label: String?) {
        update(prefs) { withLabel(it, key, label) }
    }

    /** Removes the host and with it the choice to allow or block it. */
    fun forget(prefs: SharedPreferences, key: String) {
        update(prefs) { without(it, key) }
        setSync(prefs, key, on = true)
    }

    fun forgetAll(prefs: SharedPreferences) {
        update(prefs) { emptyList() }
        prefs.edit().remove(KEY_SYNC_OFF).apply()
    }

    fun removePairing(prefs: SharedPreferences, key: String) {
        update(prefs) { withoutPairing(it, key) }
    }

    /** The record keys of the PCs profile sync is switched off for. */
    const val KEY_SYNC_OFF = "profile_sync_off_hosts"

    fun syncOffKeys(prefs: SharedPreferences): Set<String> =
        prefs.getStringSet(KEY_SYNC_OFF, emptySet()).orEmpty()

    fun setSync(prefs: SharedPreferences, key: String, on: Boolean) {
        val before = syncOffKeys(prefs)
        val after = withSync(before, key, on)
        if (after != before) prefs.edit().putStringSet(KEY_SYNC_OFF, after).apply()
    }

    // endregion
}
